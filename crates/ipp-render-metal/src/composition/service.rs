//! Metal device lifetime, resource registration and the root frame boundary.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use ipp_core::systems::render::plot_presentation::RenderEntity;
use ipp_core::{
    HostRuntime, OutputKind, OutputPublicationObservation, OutputRef, PublishedSceneTraversal,
    WorldViewport,
    services::web_content::{WebContentImageId, WebContentRequestId},
    systems::{
        canvas::CanvasPaintEntry, render::plot_presentation::label_layout::PlotLabelLayoutState,
    },
};
use ipp_render_scene::screen_damage::ScreenDamage;
use ipp_render_scene::statistics::{RenderStatistics, SurfaceCacheDiagnostic};

use super::{
    BACKGROUND, DrawResources, ImageKey, MetalFrameSummary, MetalPresentation, MetalRenderError,
    OutputSource, RetainedImage, camera_images::fullscreen_camera,
};
use crate::{
    assets,
    canvas::{CanvasPlacement, CanvasProjection, CanvasScene},
    canvas_batches::CanvasBatches,
    canvas_images::{ProjectedPaint, SurfaceActivity},
    derived_meshes::DerivedMeshes,
    device::{Device, Material, Object},
    lighting::LightSelections,
    particles,
    paths::PathCache,
    shaders,
    web_images::{self, MetalWebImage, WebImages},
};

/// Metal device and resource loaders for one Host's offscreen presentation.
pub struct MetalRenderService {
    pub(super) device: Rc<Device>,
    pub(super) statistics: RenderStatistics,
    pub(super) readback_ms: f64,
    pub(super) surfaces: Vec<(RenderEntity, SurfaceCacheDiagnostic)>,
    pub(super) surface_scratch: Vec<(RenderEntity, SurfaceCacheDiagnostic)>,
    pub(super) traversal: PublishedSceneTraversal,
    viewport: Option<(u32, u32)>,
    pub(super) instances: Vec<Material>,
    pub(super) sprites: Vec<particles::Sprite>,
    pub(super) paths: RefCell<PathCache>,
    pub(super) generated: DerivedMeshes,
    pub(super) plot_layouts: BTreeMap<OutputRef, PlotLabelLayoutState>,
    pub(super) light_selections: LightSelections,
    pub(super) targets: BTreeMap<ImageKey, RetainedImage>,
    pub(super) projected_paints: BTreeMap<(OutputRef, OutputRef), ProjectedPaint>,
    pub(super) canvas_batches: RefCell<CanvasBatches>,
    root_damage: Option<ScreenDamage<crate::canvas_batches::Recording>>,
    pub(super) frame_number: u64,
    pub(super) surface_budget: usize,
    pub(super) surface_activity: BTreeMap<RenderEntity, SurfaceActivity>,
    pub(super) shadows: BTreeMap<OutputRef, (u32, u64, Rc<Object>)>,
    pub(super) web_images: WebImages,
    #[cfg(feature = "instrumentation")]
    gpu_timing: crate::device::gpu_timing::GpuTiming,
}

impl MetalRenderService {
    /// Initial Host limit, bounding offscreen attachments and readback allocations.
    pub const MAX_VIEWPORT: u32 = 4096;

    /// Create Metal objects on the Host thread and register the typed GPU loaders.
    pub fn install(host: &mut HostRuntime) -> Result<Self, String> {
        let device = Rc::new(Device::new()?);
        let mesh_device = device.clone();
        host.asset_resources_mut()
            .register_graphics_loader(ipp_core::MESH_TYPE, move || {
                assets::mesh_loader(mesh_device.clone())
            })?;
        let texture_device = device.clone();
        host.asset_resources_mut()
            .register_graphics_loader(ipp_core::TEXTURE_TYPE, move || {
                assets::texture_loader(texture_device.clone())
            })?;

        let shader_device = device.clone();
        host.asset_resources_mut().register_graphics_loader(
            ipp_core::services::asset_management::formats::shader::SHADER_TYPE,
            move || shaders::loader(shader_device.clone()),
        )?;
        Ok(Self {
            device,
            statistics: RenderStatistics::default(),
            readback_ms: 0.0,
            surfaces: Vec::new(),
            surface_scratch: Vec::new(),
            sprites: Vec::new(),
            traversal: PublishedSceneTraversal::default(),
            viewport: None,
            instances: Vec::with_capacity(Material::MAX_INSTANCES),
            paths: RefCell::default(),
            generated: DerivedMeshes::default(),
            plot_layouts: BTreeMap::new(),
            light_selections: LightSelections::default(),
            targets: BTreeMap::new(),
            projected_paints: Default::default(),
            canvas_batches: RefCell::default(),
            root_damage: None,
            frame_number: 0,
            surface_budget: 4 * ipp_render_scene::surface_budget::TARGET_PIXELS as usize,
            surface_activity: BTreeMap::new(),
            shadows: BTreeMap::new(),
            web_images: WebImages::default(),
            #[cfg(feature = "instrumentation")]
            gpu_timing: Default::default(),
        })
    }

    /// Replace failed command storage while preserving the Host and its asset identities.
    pub fn recover(&mut self, host: &mut HostRuntime) -> Result<(), MetalRenderError> {
        let device = Device::new().map_err(MetalRenderError::Device)?;
        if let Some((width, height)) = self.viewport
            && !device.resize(width, height)
        {
            return Err(MetalRenderError::Device(
                "could not restore frame attachments".into(),
            ));
        }

        if let Some(layer) = self.device.presentation_layer() {
            device
                .set_layer(Some(layer))
                .map_err(MetalRenderError::Device)?;
        }

        self.root_damage = None;
        self.statistics = RenderStatistics::default();
        self.readback_ms = 0.0;
        self.surfaces.clear();
        self.surface_activity.clear();
        self.targets.clear();
        self.projected_paints.clear();
        *self.canvas_batches.get_mut() = CanvasBatches::default();
        self.shadows.clear();
        host.web_content_mut().renderer_invalidated();
        self.web_images = WebImages::default();
        *self.paths.get_mut() = PathCache::default();
        self.generated = DerivedMeshes::default();
        self.plot_layouts.clear();
        self.light_selections = LightSelections::default();
        self.device.replace(device);
        #[cfg(feature = "instrumentation")]
        {
            // Counter buffers are specific to the device that created them.
            let (frame, passes) = self.gpu_timing.enabled();
            self.set_gpu_timing(frame, passes);
        }

        let resources = host.asset_resources_mut();
        let graphics: Vec<_> = resources
            .iter()
            .filter(|resource| {
                [
                    ipp_core::MESH_TYPE,
                    ipp_core::TEXTURE_TYPE,
                    ipp_core::services::asset_management::formats::shader::SHADER_TYPE,
                ]
                .contains(&resource.source().kind)
            })
            .map(|resource| resource.key())
            .collect();
        for key in graphics {
            resources.invalidate_graphics(key);
        }
        Ok(())
    }

    /// Retire storage after the last exact World publication releases each image.
    pub fn prune_web_images(&mut self, host: &HostRuntime) {
        self.web_images.prune(host);
    }

    /// Reserve exact image authority before asking a producer for accelerated paint.
    pub fn reserve_web_image(
        &self,
        host: &mut HostRuntime,
        request: WebContentRequestId,
        size: [u32; 2],
        outstanding_bytes: usize,
        outstanding_images: usize,
    ) -> Result<WebContentImageId, String> {
        if size.contains(&0) || size.iter().any(|&value| value > Self::MAX_VIEWPORT) {
            return Err("accelerated web image dimensions exceed the device bounds".into());
        }
        if !self.web_images.can_reserve(
            outstanding_bytes.saturating_add(web_images::private_bytes(size)),
            outstanding_images.saturating_add(1),
        ) {
            return Err("accelerated web image allocation budget exhausted".into());
        }
        web_images::reserve(host, request, size)
    }

    /// Allocate the Core Animation destination after reserving its staging budget.
    pub fn web_layer(
        &self,
        size: [u32; 2],
        byte_budget: usize,
    ) -> Result<crate::MetalWebLayer, String> {
        if size.contains(&0)
            || size.iter().any(|&axis| axis > Self::MAX_VIEWPORT)
            || web_images::private_bytes(size) / 2 > byte_budget
        {
            return Err("Invalid WebKit staging dimensions or budget".into());
        }
        self.device.web_layer(size, byte_budget)
    }

    /// Finish all preceding Core Animation writes and normalize the bottom-up layer.
    pub fn import_web_layer(&self, layer: &crate::MetalWebLayer) -> Result<MetalWebImage, String> {
        MetalWebImage::from_layer(&self.device, layer)
    }

    /// Import callback-borrowed BGRA IOSurface data into a private texture through Metal.
    ///
    /// # Safety
    ///
    /// The producer must supply a live, immutable IOSurface for the entire call.
    /// Metal reads finish before the call returns. The renderer never retains the source.
    pub unsafe fn import_web_image(
        &self,
        surface: *mut std::ffi::c_void,
        size: [u32; 2],
        byte_budget: usize,
    ) -> Result<MetalWebImage, String> {
        // SAFETY: The producer promises the IOSurface stays live and immutable
        // until synchronous GPU conversion completes.
        unsafe { MetalWebImage::import(&self.device, surface, size, byte_budget) }
    }

    /// Publish a private texture only for the exact reserved and still-live request.
    pub fn complete_web_image(
        &mut self,
        host: &mut HostRuntime,
        request: WebContentRequestId,
        image: WebContentImageId,
        texture: MetalWebImage,
    ) -> Result<(), String> {
        self.web_images.complete(host, request, image, texture)
    }

    /// Test the byte limit on optional Canvas images independently of the
    /// separate child Camera and renderer working storage limits.
    #[cfg(any(test, feature = "instrumentation"))]
    pub fn set_surface_cache_budget(&mut self, bytes: usize) {
        self.surface_budget = bytes;
    }

    /// Current optional Canvas image limit in bytes.
    #[cfg(any(test, feature = "instrumentation"))]
    pub fn surface_cache_budget(&self) -> usize {
        self.surface_budget
    }

    /// Actual GPU identity reported by Metal.
    pub fn device_name(&self) -> String {
        self.device.name()
    }

    /// Select command-buffer and render-pass timing for subsequent draws
    /// without readback. Return the independently enabled capabilities.
    #[cfg(feature = "instrumentation")]
    pub fn set_gpu_timing(&mut self, frame: bool, passes: bool) -> (bool, bool) {
        self.gpu_timing = self.device.gpu_timing(frame, passes);
        self.gpu_timing.enabled()
    }

    /// Allocate or retain the exact offscreen extent before a surface rebind.
    pub fn configure(&mut self, viewport: WorldViewport) -> Result<(), MetalRenderError> {
        if viewport.width == 0
            || viewport.height == 0
            || !viewport.device_pixel_ratio.is_finite()
            || viewport.device_pixel_ratio <= 0.0
            || viewport.width > Self::MAX_VIEWPORT
            || viewport.height > Self::MAX_VIEWPORT
        {
            return Err(MetalRenderError::InvalidViewport);
        }
        if !self.device.resize(viewport.width, viewport.height) {
            return Err(MetalRenderError::Device(
                "could not allocate frame attachments".into(),
            ));
        }
        self.root_damage = None;
        self.viewport = Some((viewport.width, viewport.height));
        Ok(())
    }

    /// Mirror completed root frames to a host-owned Core Animation layer on the same GPU.
    /// The embedding Host owns the layer's view, drawable size and event loop.
    pub fn set_presentation_layer(
        &self,
        layer: Option<objc2::rc::Retained<objc2_quartz_core::CAMetalLayer>>,
    ) -> Result<(), MetalRenderError> {
        self.device
            .set_layer(layer)
            .map_err(MetalRenderError::Device)
    }

    /// Synchronously sample the retained offscreen target immediately after a validated
    /// presentation. This queues only a copy and leaves ordinary capture timing untouched.
    pub fn read_region(
        &self,
        origin: [u32; 2],
        size: [u32; 2],
        pixels: &mut [u8],
    ) -> Result<(), MetalRenderError> {
        objc2::rc::autoreleasepool(|_| self.device.read_region(origin, size, pixels))
            .map_err(MetalRenderError::Device)
    }

    /// Present an exact output publication and optionally read back top-left RGBA8.
    pub fn draw(
        &mut self,
        host: &HostRuntime,
        view: MetalPresentation,
        capture: Option<&mut [u8]>,
        observations: &mut [OutputPublicationObservation],
    ) -> Result<MetalFrameSummary, MetalRenderError> {
        let result =
            objc2::rc::autoreleasepool(|_| self.draw_frame(host, view, capture, observations));
        if result.is_err() {
            self.surface_activity.clear();
            self.projected_paints.clear();
            *self.canvas_batches.get_mut() = CanvasBatches::default();
        }
        result
    }

    fn draw_frame(
        &mut self,
        host: &HostRuntime,
        view: MetalPresentation,
        capture: Option<&mut [u8]>,
        observations: &mut [OutputPublicationObservation],
    ) -> Result<MetalFrameSummary, MetalRenderError> {
        let MetalPresentation {
            output,
            publication,
            viewport,
            time,
        } = view;
        #[cfg(feature = "instrumentation")]
        let _profile_context = host.profile_scope();
        #[cfg(feature = "instrumentation")]
        let _draw_allocations = ipp_core::profiling::AllocationScope::render_draw();
        #[cfg(feature = "instrumentation")]
        let _cpu_trace = ipp_core::profiling::CpuTraceScope::new("MetalRenderService.draw");

        if self.viewport != Some((viewport.width, viewport.height)) {
            return Err(MetalRenderError::InvalidViewport);
        }
        self.paths.get_mut().next_frame();
        self.frame_number = self.frame_number.saturating_add(1);
        self.canvas_batches.get_mut().begin_frame(self.frame_number);
        self.generated.retain(self.frame_number);
        self.light_selections.begin_frame(host, self.frame_number);
        self.plot_layouts.retain(|&output, _| {
            host.latest_publication(output.world().id())
                .and_then(|publication| host.output(publication, output))
                .is_some()
        });
        self.projected_paints
            .retain(|_, p| self.frame_number - p.frame <= 1);
        self.targets
            .retain(|_, image| self.frame_number - image.frame <= 1);
        self.shadows
            .retain(|_, (_, frame, _)| self.frame_number - *frame <= 1);
        let root_canvas = if output.kind() == OutputKind::Canvas {
            Some(
                CanvasScene::new(host, output, publication)
                    .ok_or(MetalRenderError::InvalidCanvas)?,
            )
        } else {
            None
        };
        let mut frame = self.device.frame().map_err(MetalRenderError::Device)?;
        #[cfg(feature = "instrumentation")]
        if capture.is_none() {
            frame.enable_gpu_timing(&self.gpu_timing);
        }
        let mut summary = MetalFrameSummary::default();
        let mut draw = DrawResources {
            root: output,
            overlay: None,
            paint_pixels: 0,
            old_damage: self.root_damage.take(),
            next_damage: None,
            frame: &mut frame,
            summary: &mut summary,
            images: BTreeMap::new(),
            surfaces: std::mem::take(&mut self.surface_scratch),
            fullscreen: root_canvas.and_then(|scene| fullscreen_camera(host, scene)),
            included: BTreeMap::new(),
            viewport: [viewport.width, viewport.height],
            target_pixels: 0,
            cached_pixels: 0,
            time,
        };
        let source = OutputSource {
            output,
            publication,
        };
        let extent = draw.viewport.map(f64::from);
        self.prepare_children(host, source, extent, &mut draw, 0)?;
        if let Some(scene) = root_canvas {
            let repaint = draw.root_repaint(host, scene, None);
            if repaint.is_none()
                && let Some((first, painters)) = scene.canvas.entries.split_first()
                && let CanvasPaintEntry::Attachment(slot) = first.as_ref()
                && scene
                    .child(host, slot)
                    .is_some_and(|(output, _)| output.kind() == OutputKind::Camera)
            {
                draw.overlay = self.prepare_projected_paint(
                    host,
                    scene,
                    painters,
                    None,
                    draw.viewport,
                    &CanvasProjection::viewport(scene.canvas.logical_extent),
                    &mut draw,
                )?;
            }
            #[cfg(feature = "instrumentation")]
            if draw.fullscreen.is_none() {
                draw.frame
                    .gpu_scope(crate::MetalGpuScope::Canvas, output.world(), None);
            }
            if let Some((background, extent)) = draw.fullscreen {
                self.camera_pass(host, background, extent, None, &mut draw)?;
            } else if !draw.frame.render_pass(
                None,
                BACKGROUND,
                None,
                None,
                repaint.as_ref().map(|r| r.scissor),
            ) {
                return Err(MetalRenderError::Device(
                    "could not encode Canvas pass".into(),
                ));
            }
            self.draw_canvas_region(
                host,
                scene,
                &CanvasPlacement::root(scene.canvas.logical_extent),
                &CanvasProjection::viewport(scene.canvas.logical_extent),
                &mut draw,
                repaint.as_ref(),
            );
        } else {
            self.camera_pass(host, source, extent, None, &mut draw)?;
        }
        let next_damage = draw.next_damage;
        let included = draw.included;
        let surfaces = draw.surfaces;

        self.paths
            .get_mut()
            .rasterize_glyphs(&self.device)
            .map_err(|error| MetalRenderError::Device(error.into()))?;
        let work = frame.finish(capture).map_err(MetalRenderError::Device)?;
        summary.draw_calls = summary
            .draw_calls
            .saturating_sub(work.merged)
            .saturating_add(work.mask_draws);
        summary.triangles = summary.triangles.saturating_add(work.mask_triangles);
        self.finish_statistics(work.statistics, work.readback_ms, surfaces);
        #[cfg(feature = "instrumentation")]
        {
            summary.gpu_elapsed_ns = work.gpu.elapsed_ns;
            summary.gpu_passes = work.gpu.passes;
            summary.gpu_dropped = work.gpu.dropped;
        }

        summary.glyphs = self.paths.get_mut().glyph_statistics();
        if summary.failed_draw_calls == 0 {
            if self.paths.get_mut().first_glyph_draws() == 0 {
                self.root_damage = next_damage.map(|damage| damage.finish(&summary.glyphs));
            }
            for observation in observations {
                observation.publication = included.get(&observation.output).copied();
            }
        }
        Ok(summary)
    }
}
