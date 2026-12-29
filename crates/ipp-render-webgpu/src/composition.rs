//! Compose child outputs in dependency order with separate upload storage for each encoded pass.

#[cfg(feature = "instrumentation")]
use crate::GpuPass;
use crate::{
    camera::CameraBuffers,
    canvas::{CanvasAssets, CanvasBinding, CanvasPass, Draws, Run},
    canvas_buffers::{CanvasBuffers, CanvasLoad},
    canvas_device::RecordBuffer,
    canvas_images::{CacheEntry, CacheKey},
    canvas_scratch::CanvasScratch,
    device::{Graphics, Target},
    paths::PathCache,
    scene::Scene,
    service::{FrameSummary, RenderError},
};
use ipp_core::WorldViewport;
use ipp_core::{
    HostRuntime, OutputKind, OutputRef, WorldPublicationId, systems::canvas::CanvasPaintEntry,
};
use ipp_render_scene::{
    canvas::{
        CanvasPlacement, CanvasProjection, CanvasScene, PaintSources, PlacedChild,
        image_layer_order, surface_projection,
    },
    canvas_images::{CanvasContent, fullscreen_camera, image_projection},
    lighting::Lighting,
    screen_damage::{CanvasSurfaceView, Repaint, ScreenDamage},
    statistics::SurfaceCachePresentation as Mode,
    surface_budget::{
        self, SurfaceBudgetView, SurfaceHistory, TARGET_PIXELS, anchor_distance, image_policy,
    },
};
use std::collections::BTreeMap;

type ImageKey = (OutputRef, [u64; 2]);

pub(super) struct Composition {
    scene: Scene,
    plot_layouts: BTreeMap<
        OutputRef,
        ipp_core::systems::render::plot_presentation::label_layout::PlotLabelLayoutState,
    >,
    paths: PathCache,
    cached: BTreeMap<CacheKey, CacheEntry>,
    pub(super) cache_budget: usize,
    shadows: BTreeMap<OutputRef, (crate::device::ShadowAtlas, u64)>,
    images: BTreeMap<ImageKey, crate::camera_images::CameraImage>,
    canvas_buffers: Vec<CanvasBuffers>,
    canvas_scratch: CanvasScratch,
    cameras: Vec<CameraBuffers>,
    canvas_white: wgpu::BindGroup,
    empty_path: RecordBuffer,
    frame: u64,
    pub(super) damage: Option<ScreenDamage<Vec<Run>>>,
    overlay: Option<Overlay>,
    surface_paints: BTreeMap<(OutputRef, OutputRef), SurfacePaint>,
}

impl Composition {
    /// Frozen publications can lose HTML image authority independently of their revision.
    #[cfg(target_arch = "wasm32")]
    pub fn invalidate_web_images(&mut self) {
        self.cached.clear();
        self.images.clear();
        self.damage = None;
        self.overlay = None;
        self.surface_paints.clear();
    }

    pub fn new(gpu: &Graphics, canvas_white: wgpu::BindGroup) -> Self {
        Self {
            cached: BTreeMap::new(),
            cache_budget: TARGET_PIXELS as usize * 4,
            scene: Scene::default(),
            plot_layouts: BTreeMap::new(),
            paths: PathCache::default(),
            images: BTreeMap::new(),
            shadows: BTreeMap::new(),
            canvas_buffers: Vec::new(),
            canvas_scratch: CanvasScratch::default(),
            cameras: Vec::new(),
            canvas_white,
            empty_path: RecordBuffer::new(gpu, 2, 1),
            frame: 0,
            damage: None,
            overlay: None,
            surface_paints: BTreeMap::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        gpu: &Graphics,
        host: &HostRuntime,
        target: &Target,
        encoder: &mut crate::device::FrameEncoder,
        white: &wgpu::BindGroup,
        identity: &wgpu::BindGroup,
        output: OutputRef,
        publication: WorldPublicationId,
        time: f64,
    ) -> Result<FrameSummary, RenderError> {
        self.frame += 1;
        self.scene.begin_frame(host, self.frame);
        self.paths.next_frame();
        self.surface_paints.retain(|_, p| self.frame - p.frame <= 1);
        self.plot_layouts.retain(|&output, _| {
            host.latest_publication(output.world().id())
                .and_then(|id| host.output(id, output))
                .is_some()
        });
        self.cached.retain(|_, image| self.frame - image.frame <= 1);
        self.shadows.retain(|_, (_, last)| self.frame - *last <= 1);
        self.images.retain(|_, image| self.frame - image.frame <= 1);
        let extent = [target.color.width(), target.color.height()];
        let old_damage = self.damage.take();
        let mut frame = Frame {
            state: self,
            gpu,
            host,
            encoder,
            white,
            identity,
            viewport: extent,
            summary: Default::default(),
            camera: 0,
            canvas: 0,
            pixels: 0,
            cache_bytes: 0,
            time,
            old_damage,
            next_damage: None,
            repaint: None,
            forward: Vec::new(),
        };
        match output.kind() {
            OutputKind::Camera => {
                frame.camera(target, output, publication, extent.map(f64::from), 0)?
            }
            OutputKind::Canvas => {
                let scene = CanvasScene::new(host, output, publication)
                    .ok_or(RenderError::Draw("Invalid root Canvas"))?;
                let logical = scene.canvas.logical_extent;
                let direct = fullscreen_camera(host, scene);
                if direct.is_none() {
                    frame.damage(scene, target, None);
                }
                if let Some((camera, id, size)) = direct {
                    frame.camera(target, camera, id, size, 1)?;
                }
                let attachments = scene
                    .canvas
                    .entries
                    .iter()
                    .any(|e| matches!(e.as_ref(), CanvasPaintEntry::Attachment(_)));
                if attachments {
                    frame.overlay(scene, target, direct.is_some())?;
                    return frame.finish();
                }
                let mut draws = frame.state.canvas_scratch.take();
                draws.target_size = Some([target.color.width(), target.color.height()]);
                frame.canvas(
                    scene,
                    &CanvasPlacement::root(logical),
                    &CanvasProjection::viewport(logical),
                    None,
                    0,
                    0,
                    &mut draws,
                    0,
                    direct.is_some(),
                )?;
                frame.encode(
                    target,
                    &mut draws,
                    direct.is_none() && frame.repaint.is_none(),
                    #[cfg(feature = "instrumentation")]
                    GpuPass::Canvas((!attachments).then_some(output.world())),
                )?;
                frame.state.canvas_scratch.recycle(draws);
            }
        }
        // The attached-root path returns above. No other root can replay its overlay.
        frame.state.overlay = None;
        frame.finish()
    }
}

// Only a single analytic root has one scene depth at every covered pixel.
struct SurfacePaint {
    view: CanvasSurfaceView,
    revisions: [u64; 4],
    extent: [f32; 2],
    size: [u32; 2],
    image: Option<Target>,
    frame: u64,
}

struct Overlay {
    flattened: Option<(Draws, CanvasBuffers)>,
    size: [u32; 2],
    camera_images: Vec<wgpu::BindGroup>,
    skip_first: bool,
    sources: Vec<(OutputRef, CanvasContent)>,
    draws: Draws,
    buffers: CanvasBuffers,
}

struct Frame<'a> {
    state: &'a mut Composition,
    gpu: &'a Graphics,
    host: &'a HostRuntime,
    encoder: &'a mut crate::device::FrameEncoder,
    white: &'a wgpu::BindGroup,
    identity: &'a wgpu::BindGroup,
    viewport: [u32; 2],
    summary: FrameSummary,
    camera: usize,
    canvas: usize,
    pixels: u64,
    cache_bytes: usize,
    time: f64,
    old_damage: Option<ScreenDamage<Vec<Run>>>,
    next_damage: Option<ScreenDamage<Vec<Run>>>,
    repaint: Option<Repaint>,
    forward: Vec<(Target, crate::camera_commands::CameraBundles)>,
}

impl Frame<'_> {
    fn take_forward(&mut self, target: &Target) -> Option<crate::camera_commands::CameraBundles> {
        let index = self
            .forward
            .iter()
            .position(|(t, _)| t.color == target.color)?;
        Some(self.forward.swap_remove(index).1)
    }

    fn flush_forward(&mut self, target: &Target) -> Result<(), RenderError> {
        if self.forward.iter().any(|(t, _)| t.color == target.color) {
            self.encode_canvas(
                target,
                &Draws::default(),
                CanvasLoad::Root,
                #[cfg(feature = "instrumentation")]
                GpuPass::Camera,
            )?;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<FrameSummary, RenderError> {
        while let Some((target, _)) = self.forward.last() {
            self.flush_forward(&target.clone())?;
        }
        self.state
            .paths
            .rasterize_glyphs(self.gpu)
            .map_err(RenderError::Draw)?;
        self.state.cameras.truncate(self.camera);
        self.state.canvas_buffers.truncate(self.canvas);
        let stats = &mut self.summary.work.statistics;
        let mut gui_bytes = self
            .state
            .canvas_buffers
            .iter()
            .map(CanvasBuffers::gui_resident_bytes)
            .sum::<u64>();
        if let Some(overlay) = &self.state.overlay {
            gui_bytes += overlay.buffers.gui_resident_bytes();
            if let Some((_, flattened)) = &overlay.flattened {
                gui_bytes += flattened.gui_resident_bytes();
            }
        }
        stats.gui_resident_bytes = gui_bytes.try_into().unwrap_or(u32::MAX);
        for (atlas, _) in self.state.shadows.values() {
            stats.shadow_resident_bytes = stats
                .shadow_resident_bytes
                .saturating_add(atlas.size.saturating_mul(atlas.size).saturating_mul(4));
        }
        self.state
            .cached
            .retain(|_, entry| entry.frame == self.state.frame);
        for entry in self.state.cached.values().filter(|e| e.image.is_some()) {
            stats.surface_cache_entries += 1;
            stats.surface_cache_resident_bytes = stats
                .surface_cache_resident_bytes
                .saturating_add(entry.resident_bytes());
        }
        self.state
            .surface_paints
            .retain(|_, paint| paint.frame == self.state.frame);
        for paint in self
            .state
            .surface_paints
            .values()
            .filter(|paint| paint.image.is_some())
        {
            stats.surface_cache_entries += 1;
            stats.surface_cache_resident_bytes = stats.surface_cache_resident_bytes.saturating_add(
                paint.size[0]
                    .saturating_mul(paint.size[1])
                    .saturating_mul(4),
            );
        }
        let glyphs = self.state.paths.glyph_statistics();
        if self.summary.failed == 0
            && self.state.paths.first_glyph_draws() == 0
            && let Some(direct) = self.next_damage
        {
            self.state.damage = Some(direct.finish(&glyphs));
        }

        stats.glyph_misses = glyphs.misses;
        stats.glyph_populates = glyphs.populates;
        stats.glyph_population_failures = glyphs.failures;
        stats.glyph_page_retirements = glyphs.retired;
        stats.glyph_pages = glyphs.pages;
        stats.glyph_resident_bytes = glyphs.bytes;

        Ok(self.summary)
    }

    #[allow(clippy::too_many_arguments)]
    fn overlay_sources(
        &mut self,
        scene: CanvasScene<'_>,
        placement: &CanvasPlacement,
        skip: usize,
        sources: &mut Vec<(OutputRef, CanvasContent)>,
        images: &mut Vec<wgpu::BindGroup>,
        included: &mut BTreeMap<OutputRef, WorldPublicationId>,
        depth: u32,
    ) -> Result<(), RenderError> {
        if depth >= 64 {
            return Err(RenderError::Draw("Canvas attachment depth exceeded"));
        }
        let c = scene.canvas;
        sources.push((c.selection, CanvasContent::from_scene(scene)));
        included.insert(c.selection, scene.world.id);
        for entry in c.entries.iter().skip(skip) {
            if let CanvasPaintEntry::Attachment(slot) = entry.as_ref()
                && let Ok(Some(child)) = scene.placed_child(self.host, placement, slot)
            {
                match child {
                    PlacedChild::Canvas(child, placed) => self.overlay_sources(
                        child,
                        &placed,
                        0,
                        sources,
                        images,
                        included,
                        depth + 1,
                    )?,
                    PlacedChild::Camera(output, id, _) => images.push(
                        self.image(output, id, slot.physical_extent, depth + 1)?
                            .image,
                    ),
                }
            }
        }
        Ok(())
    }

    fn overlay(
        &mut self,
        scene: CanvasScene<'_>,
        target: &Target,
        skip_first: bool,
    ) -> Result<(), RenderError> {
        let mut sources = Vec::new();
        let mut included = BTreeMap::new();
        let mut images = Vec::new();
        self.overlay_sources(
            scene,
            &CanvasPlacement::root(scene.canvas.logical_extent),
            usize::from(skip_first),
            &mut sources,
            &mut images,
            &mut included,
            0,
        )?;
        let size = [target.color.width(), target.color.height()];
        let previous = self.state.overlay.take();
        let reuse = previous.as_ref().is_some_and(|p| {
            p.size == size
                && p.sources == sources
                && p.camera_images == images
                && p.skip_first == skip_first
        });
        let mut overlay = previous.unwrap_or_else(|| Overlay {
            flattened: None,
            size: [0; 2],
            sources: Vec::new(),
            camera_images: Vec::new(),
            skip_first,
            draws: Draws::default(),
            buffers: Default::default(),
        });
        if !reuse {
            overlay.flattened = None;
            let first = self.state.paths.first_glyph_draws();
            overlay.sources = sources;
            overlay.camera_images = images;
            overlay.skip_first = skip_first;
            // Hits keep live runs and upload history for replay. Only a miss
            // can reuse these vectors, independently of nested camera passes.
            overlay.draws.reset();
            overlay.draws.target_size = Some([target.color.width(), target.color.height()]);
            let extent = scene.canvas.logical_extent;
            self.canvas(
                scene,
                &CanvasPlacement::root(extent),
                &CanvasProjection::viewport(extent),
                None,
                0,
                0,
                &mut overlay.draws,
                0,
                skip_first,
            )?;
            overlay.size = size;
            if first != self.state.paths.first_glyph_draws() {
                overlay.sources.clear();
            }
        }
        let new_flattened = reuse
            && overlay.flattened.is_none()
            && self.flatten_overlay(&mut overlay, scene.canvas.logical_extent)?;
        let (draws, buffers, upload) = if let Some((draws, buffers)) = &mut overlay.flattened {
            (&*draws, buffers, new_flattened)
        } else {
            (&overlay.draws, &mut overlay.buffers, !reuse)
        };
        let forward = self.take_forward(target);
        buffers.encode(
            self.gpu,
            self.encoder,
            target,
            draws,
            if skip_first {
                CanvasLoad::Load
            } else {
                CanvasLoad::Root
            },
            None,
            &self.state.canvas_white,
            &self.state.empty_path,
            &mut self.summary,
            upload,
            forward,
            #[cfg(feature = "instrumentation")]
            GpuPass::Canvas(None),
        )?;
        self.summary.included.extend(included);
        if overlay.draws.failed == 0 {
            self.state.overlay = Some(overlay);
        }
        Ok(())
    }

    fn flatten_overlay(
        &mut self,
        overlay: &mut Overlay,
        extent: [f32; 2],
    ) -> Result<bool, RenderError> {
        // Child Cameras are sampled live between groups of stable GUI paint in painter order.
        let runs = std::mem::take(&mut overlay.draws.runs);
        let is_camera = |run: &crate::canvas::Run| {
            run.image
                .as_ref()
                .is_some_and(|image| overlay.camera_images.contains(image))
        };
        let groups = || runs.chunk_by(|a, b| is_camera(a) == is_camera(b));
        let pixels = u64::from(overlay.size[0]) * u64::from(overlay.size[1]);
        let candidates = groups()
            .filter(|g| !is_camera(&g[0]) && (g.len() > 1 || g[0].end - g[0].start > 30))
            .count() as u64;
        if candidates == 0 || self.pixels + candidates * pixels > TARGET_PIXELS {
            overlay.draws.runs = runs;
            return Ok(false);
        }
        self.pixels += candidates * pixels;
        let mut composite = Draws {
            records: overlay.draws.records.clone(),
            ..Default::default()
        };
        for group in groups() {
            if is_camera(&group[0]) || group.len() == 1 && group[0].end - group[0].start <= 30 {
                for run in group {
                    let mut copy = run.clone();
                    copy.start = composite.vertices.len() as u32;
                    composite.vertices.extend_from_slice(
                        &overlay.draws.vertices[run.start as usize..run.end as usize],
                    );
                    copy.end = composite.vertices.len() as u32;
                    composite.runs.push(copy);
                }
                continue;
            }
            let image = Target::new(self.gpu, overlay.size);
            overlay.draws.runs.extend_from_slice(group);
            self.encode_canvas(
                &image,
                &overlay.draws,
                CanvasLoad::Image,
                #[cfg(feature = "instrumentation")]
                GpuPass::CacheRepaint(None),
            )?;
            overlay.draws.runs.clear();

            let mut low = [f32::INFINITY; 2];
            let mut high = [f32::NEG_INFINITY; 2];
            for run in group {
                for vertex in &overlay.draws.vertices[run.start as usize..run.end as usize] {
                    let [x, y, _, w] = vertex.clip;
                    let p = [
                        (1. + x / w) * 0.5 * extent[0],
                        (1. - y / w) * 0.5 * extent[1],
                    ];
                    for i in 0..2 {
                        low[i] = low[i].min(p[i]);
                        high[i] = high[i].max(p[i]);
                    }
                }
            }
            let pad = [
                extent[0] / overlay.size[0] as f32,
                extent[1] / overlay.size[1] as f32,
            ];
            let placement = CanvasPlacement::rectangle([
                low[0] - pad[0],
                low[1] - pad[1],
                high[0] + pad[0],
                high[1] + pad[1],
            ]);
            CanvasPass {
                plot_target: None,
                draws: &mut composite,
                projection: &CanvasProjection::viewport(extent),
                light_offset: 0,
                mapping: 0,
            }
            .draw_image(&placement, CanvasBinding::Bitmap(&image.image), extent);
        }
        overlay.draws.runs = runs;
        overlay.flattened = Some((composite, CanvasBuffers::default()));
        Ok(true)
    }

    fn damage(&mut self, scene: CanvasScene<'_>, target: &Target, view: Option<CanvasSurfaceView>) {
        let size = [target.color.width(), target.color.height()];
        if let Some((damage, repaint)) =
            ScreenDamage::prepare(self.old_damage.take(), self.host, scene, size, view)
        {
            self.next_damage = Some(damage);
            self.repaint = repaint;
        }
    }

    fn encode(
        &mut self,
        target: &Target,
        draws: &mut Draws,
        clear: bool,
        #[cfg(feature = "instrumentation")] scope: GpuPass,
    ) -> Result<(), RenderError> {
        self.encode_canvas(
            target,
            draws,
            if clear {
                CanvasLoad::Root
            } else {
                CanvasLoad::Load
            },
            #[cfg(feature = "instrumentation")]
            scope,
        )?;

        if self.canvas == 1
            && !draws.runs.is_empty()
            && let Some(direct) = &mut self.next_damage
        {
            direct.prepared = Some(std::mem::take(&mut draws.runs));
        }
        Ok(())
    }

    fn encode_canvas(
        &mut self,
        target: &Target,
        draws: &Draws,
        load: CanvasLoad,
        #[cfg(feature = "instrumentation")] scope: GpuPass,
    ) -> Result<(), RenderError> {
        if self.canvas == self.state.canvas_buffers.len() {
            self.state.canvas_buffers.push(Default::default());
        }
        let forward = self.take_forward(target);
        self.state.canvas_buffers[self.canvas].encode(
            self.gpu,
            self.encoder,
            target,
            draws,
            load,
            self.repaint.as_ref().map(|r| r.scissor),
            &self.state.canvas_white,
            &self.state.empty_path,
            &mut self.summary,
            !draws.vertices.is_empty(),
            forward,
            #[cfg(feature = "instrumentation")]
            scope,
        )?;
        self.canvas += 1;
        Ok(())
    }

    fn image(
        &mut self,
        output: OutputRef,
        id: WorldPublicationId,
        physical: [f64; 2],
        depth: u32,
    ) -> Result<Target, RenderError> {
        if depth >= 64 || physical.iter().any(|v| !v.is_finite() || *v <= 0.) {
            return Err(RenderError::Draw(
                "Invalid Camera attachment extent or depth",
            ));
        }
        let scale = (f64::from(self.viewport[0]) / physical[0])
            .min(f64::from(self.viewport[1]) / physical[1]);
        let size = physical.map(|v| (v * scale).round().max(1.) as u32);
        let key = (output, physical.map(f64::to_bits));
        if let Some(image) = self.state.images.get(&key)
            && image.frame == self.state.frame
        {
            self.summary.included.extend(&image.included);
            return Ok(image.target.clone());
        }
        self.pixels += u64::from(size[0]) * u64::from(size[1]);
        if self.pixels > TARGET_PIXELS {
            return Err(RenderError::Draw("Camera attachment pixel budget exceeded"));
        }
        let mut nodes = Vec::new();
        let mut publications = BTreeMap::new();
        let content = crate::camera_images::collect(
            self.host,
            Some(output),
            id,
            &mut nodes,
            &mut publications,
            0,
        )
        .map(|_| nodes);
        let mut image = self
            .state
            .images
            .remove(&key)
            .filter(|i| [i.target.color.width(), i.target.color.height()] == size)
            .unwrap_or_else(|| crate::camera_images::CameraImage {
                target: Target::new(self.gpu, size),
                frame: 0,
                content: None,
                included: Default::default(),
            });
        image.frame = self.state.frame;
        if content.is_some() && image.content == content {
            for (output, id) in &mut image.included {
                *id = publications[output];
            }
        } else {
            let parent = std::mem::take(&mut self.summary.included);
            let failures = self.summary.failed;
            self.camera(&image.target, output, id, physical, depth)?;
            self.flush_forward(&image.target)?;
            image.included = std::mem::replace(&mut self.summary.included, parent);
            image.content = content.filter(|_| self.summary.failed == failures);
        }
        self.summary.included.extend(&image.included);
        let target = image.target.clone();
        self.state.images.insert(key, image);
        Ok(target)
    }

    fn plan_surface_budget(
        &self,
        camera: OutputRef,
        visits: &mut [crate::scene::SurfaceVisit<'_>],
        view: SurfaceBudgetView,
    ) {
        for visit in visits.iter_mut().filter(|v| v.visible) {
            let entry = self.state.cached.get(&CacheKey::new(camera, visit.edge));
            if entry.is_some_and(|entry| entry.frame == self.state.frame && entry.image.is_some()) {
                continue;
            }

            let history = entry.map_or_else(SurfaceHistory::default, |entry| SurfaceHistory {
                band: entry.band,
                paint: entry.seen_paint,
                refresh: entry.refresh,
            });
            visit.request = view.request(
                self.host,
                visit.edge,
                visit.model,
                visit.interaction_eligible,
                history,
                CanvasContent::leaf::<crate::shaders::Program>,
            );
        }
        surface_budget::admit(
            visits,
            |visit| visit.request.as_mut(),
            self.pixels,
            self.state.cache_budget.saturating_sub(self.cache_bytes),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn cached_canvas(
        &mut self,
        camera_output: OutputRef,
        visit: &crate::scene::SurfaceVisit<'_>,
        scene: CanvasScene<'_>,
        view: [f32; 16],
        camera: [f32; 16],
        lighting: &Lighting,
        depth: u32,
    ) -> Result<Option<Target>, RenderError> {
        let Some(geometry) = &visit.edge.surface_geometry else {
            return Ok(None);
        };
        let layer_depth = ipp_render_scene::canvas::surface_layer_depth(self.host, visit.edge);
        let layered = layer_depth != 0.;
        let affine = geometry.exact_affine(0.).is_some();
        let authored = visit.edge.surface_cache_policy;
        if authored.is_none() && (affine || !layered) {
            return Ok(None);
        }

        let policy = image_policy(visit.edge);
        let key = CacheKey::new(camera_output, visit.edge);
        let mut entry = self.state.cached.remove(&key).unwrap_or_default();
        let distance = anchor_distance(visit.model, camera);
        entry.band = Some(entry.band.map_or_else(
            || policy.initial_band(distance),
            |previous| policy.band(distance, previous),
        ));

        let mode = if entry.frame == self.state.frame && entry.image.is_some() {
            Mode::Reused
        } else {
            self.plan_canvas_image(
                &mut entry,
                visit,
                scene,
                view,
                lighting,
                depth,
                geometry,
                policy,
                affine,
                layer_depth,
            )?
        };
        // Required images must retain flattened color and layer ownership.
        // On failure do not silently substitute independent, exposed layers.
        let unavailable = !affine && !matches!(mode, Mode::Reused | Mode::Repainted);
        entry.frame = self.state.frame;
        let world = visit.edge.token.parent().id();
        if unavailable {
            let diagnostic = entry.record(visit.edge.anchor, Mode::Unavailable, self.time);
            self.summary.work.observe_presentation(world, diagnostic);
        } else {
            self.summary
                .work
                .observe(world, entry.record(visit.edge.anchor, mode, self.time));
        }
        let target = entry.image.as_ref().map(|image| {
            self.summary.included.extend(&image.included);
            image.target.clone()
        });
        self.state.cached.insert(key, entry);
        Ok(target)
    }

    #[allow(clippy::too_many_arguments)]
    fn plan_canvas_image(
        &mut self,
        entry: &mut CacheEntry,
        visit: &crate::scene::SurfaceVisit<'_>,
        scene: CanvasScene<'_>,
        view: [f32; 16],
        lighting: &Lighting,
        depth: u32,
        geometry: &ipp_core::systems::surface::SurfaceGeometry,
        policy: ipp_core::systems::surface::SurfaceCachePolicy,
        affine: bool,
        layer_depth: f32,
    ) -> Result<Mode, RenderError> {
        #[cfg(feature = "instrumentation")]
        let _cache_trace =
            ipp_core::profiling::CpuTraceScope::new("WebGpuRenderService.surface-cache");
        use crate::canvas_images::CachedCanvas;
        let layered = layer_depth != 0.;
        let interaction = visit.interaction_eligible && scene.canvas.interaction.requires_direct();
        let band = entry.band.unwrap_or(0);
        let paint = scene.canvas.paint_revision;
        let changed = entry.seen_paint.replace(paint) != Some(paint);
        if affine {
            if layered {
                return Ok(Mode::Layered);
            }
            if interaction {
                return Ok(Mode::Interaction);
            }
            if band == 0 {
                return Ok(Mode::Near);
            }
        }

        if affine
            && entry
                .refresh
                .direct_while_animated(policy.force_cache, changed)
        {
            return Ok(Mode::Animated);
        }

        let Some(request) = &visit.request else {
            return Ok(Mode::Unavailable);
        };
        let (size, pixels, content) = (request.size, request.pixels, request.content);
        let bytes = (pixels * 4) as usize;
        // A child Camera may have submitted an image since the prepass.
        if !request.admitted
            || self.pixels + pixels > TARGET_PIXELS
            || (affine && self.cache_bytes.saturating_add(bytes) > self.state.cache_budget)
        {
            return Ok(Mode::Fallback);
        }

        let previous = entry.image.take().filter(|old| {
            old.target.color.width() == size[0]
                && old.target.color.height() == size[1]
                && old.target.owner.is_some() == layered
        });
        let current = content.is_some()
            && previous
                .as_ref()
                .is_some_and(|image| image.content == content);
        let limited = !current
            && !layered
            && self.time >= entry.painted_at
            && previous
                .as_ref()
                .and_then(|image| image.content)
                .zip(content)
                .is_some_and(|(old, next)| old.same_resources(&next));
        let due = self.time - entry.painted_at >= policy.refresh_interval_at(band) - 1e-9;
        if affine
            && entry
                .refresh
                .capped_repaint(policy.force_cache, limited && due && changed)
        {
            return Ok(Mode::Animated);
        }

        self.pixels += pixels;
        if affine {
            self.cache_bytes += bytes;
        }
        if current || (limited && !due) {
            // A rate-limited image still contains its older publication.
            let mut image = previous.expect("a reusable image exists");
            if current {
                image.included.insert(visit.output, visit.publication);
            }
            entry.image = Some(image);
            return Ok(Mode::Reused);
        }

        let old_damage = previous.as_ref().and_then(|image| image.damage.as_ref());
        let damage = (content.is_some() && !layered).then(|| {
            ipp_render_scene::canvas_damage::CanvasDamage::capture(
                self.host, scene, size, old_damage,
            )
        });
        let repaint = damage.as_ref().and_then(|next| {
            let scissor = next.region(old_damage)?;
            Some(Repaint {
                scissor,
                indices: next.indices(scissor).collect(),
            })
        });
        let region = repaint.as_ref().map(|r| r.scissor);
        #[cfg(feature = "instrumentation")]
        let _damage_trace =
            region.map(|_| ipp_core::profiling::CpuTraceScope::new("WebGpuCanvasDamage.repaint"));

        let target = previous.map_or_else(
            || {
                self.summary.work.statistics.surface_cache_allocations += 1;
                Target::canvas_image(self.gpu, size, layered)
            },
            |c| c.target,
        );
        let extent = scene.canvas.logical_extent;
        let projection = image_projection(geometry, extent, view, visit.model);
        let parent = std::mem::take(&mut self.summary.included);
        let failures = self.summary.failed;
        let first = self.state.paths.first_glyph_draws();
        let mut draws = self.state.canvas_scratch.take();
        draws.target_size = Some(size);
        add_lighting(&mut draws, lighting);
        // A retained child has its own damage history and transparent clear.
        // Never use the root framebuffer's scissor or entry list here.
        let parent_repaint = std::mem::replace(&mut self.repaint, repaint);
        self.canvas(
            scene,
            &CanvasPlacement::root(extent),
            &projection,
            None,
            0,
            0,
            &mut draws,
            depth,
            false,
        )?;
        #[cfg(feature = "instrumentation")]
        let scope = GpuPass::CacheRepaint(Some(scene.canvas.selection.world()));
        self.encode_canvas(
            &target,
            &draws,
            CanvasLoad::Image,
            #[cfg(feature = "instrumentation")]
            scope,
        )?;
        if layered {
            self.encode_canvas(
                &target,
                &draws,
                CanvasLoad::Owner,
                #[cfg(feature = "instrumentation")]
                scope,
            )?;
        }
        self.state.canvas_scratch.recycle(draws);
        self.repaint = parent_repaint;
        let included = std::mem::replace(&mut self.summary.included, parent);
        if self.summary.failed != failures {
            return Ok(Mode::Fallback);
        }
        self.summary.work.repaint(size, region);
        let stable = first == self.state.paths.first_glyph_draws();
        entry.image = Some(CachedCanvas {
            target,
            damage: if stable {
                damage
            } else {
                None
            },
            content: if stable {
                content
            } else {
                None
            },
            included,
        });
        Ok(Mode::Repainted)
    }

    #[allow(clippy::too_many_arguments)]
    fn surface_paint(
        &mut self,
        camera: OutputRef,
        child: CanvasScene<'_>,
        surface: &ipp_render_scene::analytic_surface::AnalyticSurface<'_>,
        view: CanvasSurfaceView,
        size: [u32; 2],
        placement: &CanvasPlacement,
        draws: &mut Draws,
        depth: u32,
    ) -> Result<bool, RenderError> {
        let canvas = child.canvas;
        if surface.needs_near_root()
            || self.repaint.is_some()
            || canvas.entries.len() < 2
            || canvas.interaction.requires_direct()
            || canvas
                .entries
                .iter()
                .any(|entry| ipp_render_scene::canvas::live_paint(entry))
        {
            return Ok(false);
        }
        let key = (camera, canvas.selection);
        let revisions = [
            canvas.layout_revision,
            canvas.paint_revision,
            canvas.resource_revision,
            canvas.paints_revision,
        ];
        let stable = self.state.surface_paints.get(&key).is_some_and(|p| {
            p.view == view
                && p.size == size
                && p.extent == canvas.logical_extent
                && p.revisions == revisions
        });
        if !stable {
            self.state.surface_paints.insert(
                key,
                SurfacePaint {
                    view,
                    revisions,
                    extent: canvas.logical_extent,
                    size,
                    image: None,
                    frame: self.state.frame,
                },
            );
            return Ok(false);
        }

        let visible = surface.draw(
            &placement.polygon,
            ipp_render_scene::canvas::bounds(&placement.polygon),
            placement.affine.inverse().unwrap(),
        );
        let pixels = u64::from(size[0]) * u64::from(size[1]);
        if visible.is_none() || self.pixels + pixels > TARGET_PIXELS {
            return Ok(false);
        }
        self.pixels += pixels;
        let projection = CanvasProjection::Analytic(surface);
        let image = if let Some(target) = &self.state.surface_paints[&key].image {
            self.summary.work.statistics.surface_cache_reuses += 1;
            target.clone()
        } else {
            let target = Target::new(self.gpu, size);
            self.summary.work.statistics.surface_cache_allocations += 1;
            let mut paint = self.state.canvas_scratch.take();
            add_lighting(&mut paint, &view.lighting);
            let mapping = paint.records.len() as u32;
            paint.records.extend(surface.batch_mapping().0.records());
            let failures = self.summary.failed;
            self.canvas(
                child,
                placement,
                &projection,
                None,
                0,
                mapping,
                &mut paint,
                depth,
                false,
            )?;
            self.encode_canvas(
                &target,
                &paint,
                CanvasLoad::Image,
                #[cfg(feature = "instrumentation")]
                GpuPass::CacheRepaint(Some(child.canvas.selection.world())),
            )?;
            self.state.canvas_scratch.recycle(paint);
            if self.summary.failed != failures {
                self.state.surface_paints.remove(&key);
                return Ok(false);
            }
            self.summary.work.repaint(size, None);
            self.state.surface_paints.get_mut(&key).unwrap().image = Some(target.clone());
            target
        };
        self.state.surface_paints.get_mut(&key).unwrap().frame = self.state.frame;
        let mapping = draws.records.len() as u32;
        draws.records.extend(surface.batch_mapping().0.records());
        CanvasPass {
            plot_target: None,
            draws,
            projection: &projection,
            light_offset: 0,
            mapping,
        }
        .draw_image(
            placement,
            CanvasBinding::Screen(&image.image),
            canvas.logical_extent,
        );
        self.summary
            .included
            .insert(canvas.selection, child.world.id);
        Ok(true)
    }

    fn camera(
        &mut self,
        target: &Target,
        output: OutputRef,
        id: WorldPublicationId,
        extent: [f64; 2],
        depth: u32,
    ) -> Result<(), RenderError> {
        #[cfg(feature = "instrumentation")]
        let stage = ipp_core::profiling::CpuTraceScope::new("WebGpuRenderService.scene");
        let mut scene = self
            .state
            .scene
            .prepare(self.host, self.gpu, output, id, extent)?;
        #[cfg(feature = "instrumentation")]
        drop(stage);

        self.summary.work.statistics.unshadowed_lights += scene.unshadowed_lights;
        if depth == 0
            && scene.failed == 0
            && scene.batches.is_empty()
            && scene.plots.is_empty()
            && let [visit] = scene.surfaces.as_slice()
            && visit.visible
            && visit.edge.layer_spacing == 0.
            && visit.edge.surface_cache_policy.is_none()
            && let Some(child) = CanvasScene::new(self.host, visit.output, visit.publication)
            && let Some(geometry) = &visit.edge.surface_geometry
        {
            let view = CanvasSurfaceView {
                camera: output,
                projection: scene.projection,
                model: visit.model,
                geometry: geometry.clone(),
                lighting: scene.lighting,
            };
            self.damage(child, target, Some(view));
        }
        let mut shadow_bind = &self.gpu.empty_shadow.bind;
        if scene.shadow_grid > 0 {
            let size = ipp_render_scene::lighting::SHADOW_TILE * scene.shadow_grid;
            let entry = self.state.shadows.entry(output).or_insert_with(|| {
                (
                    crate::device::ShadowAtlas::new(
                        &self.gpu.device,
                        &self.gpu.shadow_layout,
                        size,
                    ),
                    0,
                )
            });
            if entry.0.size != size {
                entry.0 = crate::device::ShadowAtlas::new(
                    &self.gpu.device,
                    &self.gpu.shadow_layout,
                    size,
                );
            }
            entry.1 = self.state.frame;
            let atlas = &entry.0;
            for (tile, view) in scene.shadow_views {
                if self.camera == self.state.cameras.len() {
                    self.state.cameras.push(Default::default());
                }
                for batch in &mut scene.casters {
                    batch.camera.projection = view;
                }
                let commands = self.state.cameras[self.camera].prepare(
                    self.gpu,
                    self.white,
                    self.identity,
                    &scene.casters,
                    &scene.caster_instances,
                    &mut self.summary,
                    true,
                    &self.gpu.empty_shadow.bind,
                )?;
                crate::camera::draw_shadow(self.encoder, atlas, tile, scene.shadow_grid, &commands);
                self.camera += 1;
            }
            shadow_bind = &atlas.bind;
        }
        let mut forward = if self.repaint.is_none() {
            if self.camera == self.state.cameras.len() {
                self.state.cameras.push(Default::default());
            }
            let bundle = self.state.cameras[self.camera].prepare(
                self.gpu,
                self.white,
                self.identity,
                &scene.batches,
                &self.state.scene.instances,
                &mut self.summary,
                false,
                shadow_bind,
            )?;
            self.camera += 1;
            Some(bundle)
        } else {
            None
        };
        self.summary.failed += scene.failed;

        #[cfg(feature = "instrumentation")]
        let mut scope = if scene.batches.is_empty()
            && scene.plots.is_empty()
            && let [visit] = scene.surfaces.as_slice()
            && visit.visible
        {
            GpuPass::Surface(visit.edge.token.parent(), visit.edge.anchor)
        } else {
            GpuPass::Camera
        };

        let mut draws = self.state.canvas_scratch.take();
        draws.target_size = Some([target.color.width(), target.color.height()]);
        if !scene.surfaces.is_empty() || !scene.plots.is_empty() {
            add_lighting(&mut draws, &scene.lighting);
        }
        if !scene.plots.is_empty() {
            let planes = ipp_render_scene::camera::plot_planes(&scene.plots, scene.camera_pose)
                .map_err(|_| RenderError::Draw("Invalid plot projection"))?;
            let frame = self
                .state
                .plot_layouts
                .entry(output)
                .or_default()
                .frame(
                    &planes,
                    scene.camera_pose,
                    scene.projection,
                    WorldViewport {
                        width: target.color.width(),
                        height: target.color.height(),
                        device_pixel_ratio: 1.0,
                    },
                    self.time,
                )
                .map_err(|_| RenderError::Draw("Invalid plot projection"))?;
            for plane in frame.iter() {
                let model = plane.model;
                let projection = CanvasProjection::Plane {
                    matrix: ipp_core::math::multiply(scene.projection, model),
                    world: Some(model),
                };
                let sources = PaintSources::Plot {
                    publication: plane.publication,
                    paints: [plane.paint, None],
                };
                let placement = CanvasPlacement::rectangle(plane.plane.clip);
                let mut pass = CanvasPass {
                    plot_target: Some([target.color.width(), target.color.height()]),
                    draws: &mut draws,
                    projection: &projection,
                    light_offset: 0,
                    mapping: 0,
                };
                for primitive in plane.plane.primitives.iter() {
                    pass.primitive(
                        &sources,
                        &placement,
                        None,
                        primitive,
                        CanvasAssets {
                            host: self.host,
                            device: self.gpu,
                            paths: &mut self.state.paths,
                        },
                    );
                }
            }
        }

        self.plan_surface_budget(
            output,
            &mut scene.surfaces,
            SurfaceBudgetView {
                projection: scene.projection,
                camera: scene.camera_pose,
                viewport: [target.color.width(), target.color.height()],
            },
        );

        // The first mesh group belongs before all Canvas work. Later groups
        // split the Canvas runs at the corresponding ordered Surface boundary.
        let mut pending = forward.iter_mut().flatten().peekable();
        for (i, &index) in scene.surface_order.iter().enumerate() {
            if let Some((offset, _)) = pending.next_if(|(offset, _)| *offset == i)
                && i > 0
            {
                *offset = draws.runs.len();
                draws.bundle_boundary = *offset;
            }
            let visit = &scene.surfaces[index];
            let Some(geometry) = &visit.edge.surface_geometry else {
                continue;
            };
            // A rejected edge doesn't submit, enter the inclusion set or refresh
            // an image. Keep the per-anchor observation for the completed frame.
            if !visit.visible {
                if visit.output.kind() == OutputKind::Canvas
                    && ipp_render_scene::canvas::tracks_surface_cache(self.host, visit.edge)
                {
                    let entry = self
                        .state
                        .cached
                        .entry(CacheKey::new(output, visit.edge))
                        .or_default();
                    entry.frame = self.state.frame;
                    self.summary.work.observe(
                        visit.edge.token.parent().id(),
                        entry.record(visit.edge.anchor, Mode::Culled, self.time),
                    );
                }
                continue;
            }

            let physical = geometry.physical_extent();
            match visit.output.kind() {
                OutputKind::Canvas => {
                    let child = CanvasScene::new(self.host, visit.output, visit.publication)
                        .ok_or(RenderError::Draw("Invalid SurfaceCanvas"))?;
                    let logical = child.canvas.logical_extent;
                    let scale = std::array::from_fn(|i| physical[i] / f64::from(logical[i]));
                    let placement = CanvasPlacement::root(logical);
                    let spacing = visit.edge.layer_spacing;
                    if let Some(image) = self.cached_canvas(
                        output,
                        visit,
                        child,
                        scene.projection,
                        scene.camera_pose,
                        &scene.lighting,
                        depth + 1,
                    )? {
                        #[cfg(feature = "instrumentation")]
                        scope.cached();
                        let extent = physical.map(|v| v as f32);
                        let placement = CanvasPlacement::root(extent);
                        if image.owner.is_some() {
                            for (id, offset) in image_layer_order(
                                child,
                                geometry,
                                scene.projection,
                                visit.model,
                                spacing,
                            ) {
                                let projection = surface_projection(
                                    scene.projection,
                                    visit.model,
                                    geometry,
                                    [1.; 2],
                                    offset,
                                );
                                CanvasPass {
                                    plot_target: None,
                                    draws: &mut draws,
                                    projection: &projection,
                                    light_offset: 0,
                                    mapping: 0,
                                }
                                .draw_image(
                                    &placement,
                                    CanvasBinding::Layer(&image.image, id),
                                    extent,
                                );
                            }
                        } else {
                            let projection = surface_projection(
                                scene.projection,
                                visit.model,
                                geometry,
                                [1.; 2],
                                0.,
                            );
                            CanvasPass {
                                plot_target: None,
                                draws: &mut draws,
                                projection: &projection,
                                light_offset: 0,
                                mapping: 0,
                            }
                            .draw_image(
                                &placement,
                                CanvasBinding::Bitmap(&image.image),
                                extent,
                            );
                        }
                    } else if geometry.exact_affine(0.).is_none()
                        && ipp_render_scene::canvas::tracks_surface_cache(self.host, visit.edge)
                    {
                        self.summary.failed += 1;
                        continue;
                    } else if spacing == 0.0
                        && geometry.exact_affine(0.).is_none()
                        && let Some(mut surface) =
                            ipp_render_scene::analytic_surface::AnalyticSurface::prepare(
                                geometry,
                                scene.projection,
                                visit.model,
                                scale,
                                [target.color.width(), target.color.height()],
                            )
                    {
                        // The single-Surface root already retains damaged regions in its own target.
                        if depth > 0 || !scene.batches.is_empty() {
                            let view = CanvasSurfaceView {
                                camera: output,
                                projection: scene.projection,
                                model: visit.model,
                                geometry: geometry.clone(),
                                lighting: scene.lighting,
                            };
                            if self.surface_paint(
                                output,
                                child,
                                &surface,
                                view,
                                [target.color.width(), target.color.height()],
                                &placement,
                                &mut draws,
                                depth + 1,
                            )? {
                                #[cfg(feature = "instrumentation")]
                                scope.cached();
                                continue;
                            }
                        }
                        let roots = if surface.needs_near_root() {
                            &[false, true][..]
                        } else {
                            &[false][..]
                        };
                        for near in roots {
                            surface.select_root(*near);
                            let offset = draws.records.len() as u32;
                            draws.records.extend(surface.batch_mapping().0.records());
                            self.canvas(
                                child,
                                &placement,
                                &CanvasProjection::Analytic(&surface),
                                None,
                                0,
                                offset,
                                &mut draws,
                                depth + 1,
                                false,
                            )?;
                        }
                    } else if spacing == 0.0 {
                        let projection =
                            surface_projection(scene.projection, visit.model, geometry, scale, 0.);
                        self.canvas(
                            child,
                            &placement,
                            &projection,
                            None,
                            0,
                            0,
                            &mut draws,
                            depth + 1,
                            false,
                        )?;
                    } else {
                        for (layer, offset) in image_layer_order(
                            child,
                            geometry,
                            scene.projection,
                            visit.model,
                            spacing,
                        ) {
                            let projection = surface_projection(
                                scene.projection,
                                visit.model,
                                geometry,
                                scale,
                                offset,
                            );
                            self.canvas(
                                child,
                                &placement,
                                &projection,
                                Some(layer),
                                0,
                                0,
                                &mut draws,
                                depth + 1,
                                false,
                            )?;
                        }
                    }
                }
                OutputKind::Camera => {
                    #[cfg(feature = "instrumentation")]
                    scope.cached();
                    let image = self.image(visit.output, visit.publication, physical, depth + 1)?;
                    let projection =
                        surface_projection(scene.projection, visit.model, geometry, [1.; 2], 0.);
                    let logical = physical.map(|v| v as f32);
                    CanvasPass {
                        plot_target: None,
                        draws: &mut draws,
                        projection: &projection,
                        light_offset: 0,
                        mapping: 0,
                    }
                    .draw_image(
                        &CanvasPlacement::root(logical),
                        CanvasBinding::Bitmap(&image.image),
                        logical,
                    );
                }
            }
        }
        if let Some((offset, _)) = pending.next()
            && *offset > 0
        {
            *offset = draws.runs.len();
        }
        if let Some(bundle) = forward {
            self.forward.push((target.clone(), bundle));
        }
        if !draws.runs.is_empty() || draws.failed > 0 || self.repaint.is_some() {
            self.encode(
                target,
                &mut draws,
                false,
                #[cfg(feature = "instrumentation")]
                scope,
            )?;
        }
        self.state.canvas_scratch.recycle(draws);
        self.summary.included.insert(output, id);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn canvas(
        &mut self,
        scene: CanvasScene<'_>,
        placement: &CanvasPlacement,
        projection: &CanvasProjection<'_>,
        layer: Option<u32>,
        light_offset: u32,
        mapping: u32,
        draws: &mut Draws,
        depth: u32,
        skip_first: bool,
    ) -> Result<(), RenderError> {
        #[cfg(feature = "instrumentation")]
        let _canvas_allocations = ipp_core::profiling::AllocationScope::render_canvas();

        if depth >= 64 {
            return Err(RenderError::Draw("Canvas attachment depth exceeded"));
        }
        if let Some(runs) = self.next_damage.as_mut().and_then(|d| d.prepared.take()) {
            // The buffers still contain the full draw. Submit it again and
            // acknowledge this publication even though no upload is needed.
            draws.runs = runs;
            self.state.paths.replay_glyphs();
            self.summary
                .included
                .insert(scene.canvas.selection, scene.world.id);
            return Ok(());
        }
        let repaint_indices = self.repaint.as_ref().map(|r| r.indices.clone());
        let indices = repaint_indices.as_deref();
        let entries = &scene.canvas.entries;
        for index in usize::from(skip_first)..indices.map_or(entries.len(), <[usize]>::len) {
            let entry = &entries[indices.map_or(index, |v| v[index])];
            if layer.is_some_and(|l| l != entry.layer()) {
                continue;
            }
            let inherited_owner = draws.owner;
            draws.owner = Some(inherited_owner.unwrap_or_else(|| entry.layer()));
            match entry.as_ref() {
                CanvasPaintEntry::Primitive {
                    space,
                    primitive,
                    ..
                } => {
                    let before = draws.vertices.len() as u32;
                    CanvasPass {
                        plot_target: None,
                        draws,
                        projection,
                        light_offset,
                        mapping,
                    }
                    .primitive(
                        &PaintSources::Canvas(scene),
                        placement,
                        space.as_deref(),
                        primitive,
                        CanvasAssets {
                            host: self.host,
                            device: self.gpu,
                            paths: &mut self.state.paths,
                        },
                    );
                    use ipp_core::systems::canvas::CanvasPrimitive;
                    if draws.vertices.len() as u32 != before
                        && matches!(
                            primitive,
                            CanvasPrimitive::Box { .. } | CanvasPrimitive::Glyphs { .. }
                        )
                    {
                        self.summary.work.statistics.gui_rebuilds += 1;
                        // One text primitive can cross a path page, and boxes
                        // may instead share the preceding run's bindings.
                        for run in draws.runs.iter_mut().rev().take_while(|r| r.end > before) {
                            run.gui = true;
                        }
                    }
                }
                CanvasPaintEntry::Attachment(slot) => {
                    match scene
                        .placed_child(self.host, placement, slot)
                        .map_err(|_| RenderError::Draw("Invalid attached Canvas"))?
                    {
                        Some(PlacedChild::Canvas(child, placed)) => self.canvas(
                            child,
                            &placed,
                            projection,
                            None,
                            light_offset,
                            mapping,
                            draws,
                            depth + 1,
                            false,
                        )?,
                        Some(PlacedChild::Camera(output, id, placed)) => {
                            let target = self.image(output, id, slot.physical_extent, depth + 1)?;
                            CanvasPass {
                                plot_target: None,
                                draws,
                                projection,
                                light_offset,
                                mapping,
                            }
                            .draw_image(
                                &placed,
                                CanvasBinding::Bitmap(&target.image),
                                slot.physical_extent.map(|v| v as f32),
                            );
                        }
                        None => {}
                    }
                }
            }
            draws.owner = inherited_owner;
        }
        self.summary
            .included
            .insert(scene.canvas.selection, scene.world.id);
        Ok(())
    }
}

fn add_lighting(draws: &mut Draws, lighting: &Lighting) {
    draws
        .records
        .extend([lighting.camera, lighting.ambient_count]);
    draws.records.extend(lighting.lights.iter().flatten());
}
