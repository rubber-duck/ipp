//! Retained primitives from immutable Canvas publications.

use super::super::assets::loaders::GlTextureData;
use super::super::device::SurfacePathInstance;
use super::super::retained::analytic_glyphs::AnalyticGlyphRun;
use super::super::retained::surface_paint::{CANVAS_SURFACE, SurfacePaint};
use super::super::statistics::RenderFrameWork;
use super::super::surface::analytic::upload as upload_intersection;
use super::layering::{CanvasChild, CanvasLayering, canvas_attachment};
use super::scene::{CanvasScene, effective_clip};
use crate::{RenderDevice, RenderError, RenderService};
use ipp_core::systems::canvas::{CanvasClip, CanvasPaintEntry, CanvasPrimitive};
use ipp_render_scene::screen_damage::CanvasInputs;

/// Logical bounds cull GUI pieces. For a plain root Canvas the shared
/// damage pass also identifies individual analytic painters to replay.
#[derive(Clone, Copy)]
pub(in crate::services::render) struct CanvasRedraw<'a> {
    pub clip: CanvasClip,
    pub indices: Option<&'a [usize]>,
}

impl CanvasRedraw<'_> {
    pub fn cache(clip: CanvasClip) -> Self {
        Self {
            clip,
            indices: None,
        }
    }
}

/// One draw of a Canvas frame on the plane of its layer, the last field.
#[derive(Clone)]
pub(in crate::services::render) enum SurfaceOp {
    /// Committed GUI batches; a range never spans two layers.
    Gui(std::ops::Range<usize>, u32, usize),
    Primitive(usize, CanvasClip, u32),
    Attachment(usize, u32),
}

impl SurfaceOp {
    fn layer(&self) -> u32 {
        match self {
            Self::Gui(_, layer, _) | Self::Primitive(_, _, layer) | Self::Attachment(_, layer) => {
                *layer
            }
        }
    }
}

pub(in crate::services::render) struct PrimitiveScene<'a> {
    pub host: &'a ipp_core::HostRuntime,
    pub publication: ipp_core::WorldPublicationId,
    pub world: ipp_core::WorldRef,
    pub selection: Option<ipp_core::OutputRef>,
    pub plane: Option<super::super::plot::planes::PlotPlaneKey>,
    pub presentation: Option<&'a super::presentation::CanvasPresentation>,
}

impl<'a> PrimitiveScene<'a> {
    fn resource(
        &self,
        key: ipp_core::services::asset_management::AssetKey,
    ) -> Option<&'a ipp_core::services::asset_management::AssetProvider> {
        self.host.publication_resource(self.publication, key)
    }
}

/// Ranges into the current batch storage. Replacing the storage also
/// discards these ranges. Never retain analytic fallbacks or child draws.
pub(in crate::services::render) struct PreparedGui {
    inputs: CanvasInputs,
    mvp: [f32; 16],
    viewport: ipp_core::WorldViewport,
    atlas_generation: u64,
    ops: Vec<SurfaceOp>,
}

pub(in crate::services::render) struct CanvasDrawFrame<'a> {
    replayed: bool,
    scene: CanvasScene<'a>,
    polygon: Option<Vec<[f32; 2]>>,
    mvp: [f32; 16],
    clip: CanvasClip,
    opacity: f32,
    layering: CanvasLayering,
    paint: SurfacePaint,
    ops: Vec<SurfaceOp>,
    next: usize,
    stale_parent: bool,
    presentation: std::sync::Arc<super::presentation::CanvasPresentation>,
}

impl<'a> CanvasDrawFrame<'a> {
    /// Analytic text shares a font path, clip uniform and drawing space.
    /// Position, colour and scale remain independent per glyph. Bound each
    /// replacement to 16 KiB of instances, except for a single longer run.
    fn take_analytic_group(
        &mut self,
        first: usize,
        clip: CanvasClip,
        limit: usize,
    ) -> Option<(CanvasScene<'a>, std::ops::Range<usize>)> {
        const MAX_GLYPHS: usize = 256;

        let CanvasPrimitive::Glyphs {
            font,
            glyphs,
            ..
        } = self.scene.primitive(first)?
        else {
            return None;
        };

        let mut count = glyphs.len();
        let entry = &self.scene.canvas.entries[first];
        let mut end = first + 1;
        while let Some(SurfaceOp::Primitive(next, next_clip, layer)) = self.ops.get(self.next) {
            if *next != end
                || *layer != entry.layer()
                || *next_clip != clip
                || self.scene.canvas.entries[end].space() != entry.space()
            {
                break;
            }

            let Some(CanvasPrimitive::Glyphs {
                font: other,
                glyphs,
                ..
            }) = self.scene.primitive(end)
            else {
                break;
            };

            count += glyphs.len();
            if other != font || count > MAX_GLYPHS || end - first >= limit {
                break;
            }

            self.next += 1;
            end += 1;
        }

        (end > first + 1).then_some((self.scene, first..end))
    }
}

// Empty before changing the element lifetime. No publication reference survives;
// the equal-layout IntoIter collection retains its allocation.
fn empty_buffer<T, U>(mut values: Vec<T>) -> Vec<U> {
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<U>());
    debug_assert_eq!(std::mem::align_of::<T>(), std::mem::align_of::<U>());
    values.clear();
    values
        .into_iter()
        .map(|_| unreachable!("cleared draw buffer"))
        .collect()
}

impl<D: RenderDevice> RenderService<D> {
    /// Draw a Canvas presentation directly, or its cached image when the cache
    /// selects one. `layering` separates its layers along content Z; nested
    /// Canvases draw on their slot's plane.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::services::render) fn draw_canvas(
        &mut self,
        scene: &CanvasScene<'_>,
        mvp: [f32; 16],
        clip: CanvasClip,
        opacity: f32,
        layering: CanvasLayering,
        viewport: ipp_core::WorldViewport,
        stats: &mut RenderFrameWork,
    ) -> Result<(), RenderError> {
        self.draw_canvas_group(scene, mvp, clip, opacity, layering, viewport, stats, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::services::render) fn draw_canvas_group(
        &mut self,
        scene: &CanvasScene<'_>,
        mvp: [f32; 16],
        clip: CanvasClip,
        opacity: f32,
        layering: CanvasLayering,
        viewport: ipp_core::WorldViewport,
        stats: &mut RenderFrameWork,
        group: Option<u32>,
    ) -> Result<(), RenderError> {
        self.draw_canvas_region(
            scene, mvp, clip, opacity, layering, viewport, stats, group, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::services::render) fn draw_canvas_region(
        &mut self,
        scene: &CanvasScene<'_>,
        mvp: [f32; 16],
        clip: CanvasClip,
        opacity: f32,
        layering: CanvasLayering,
        viewport: ipp_core::WorldViewport,
        stats: &mut RenderFrameWork,
        group: Option<u32>,
        mut damage: Option<CanvasRedraw<'_>>,
    ) -> Result<(), RenderError> {
        #[cfg(feature = "instrumentation")]
        let _canvas_allocations = ipp_core::profiling::AllocationScope::render_canvas();

        if group.is_none() && self.draw_cached_canvas(scene, &mvp, clip, opacity, stats)? {
            return Ok(());
        }
        self.prepare_surface_program()?;
        self.surface_missing.clear();
        self.surface_missing_draws = 0;
        self.surface_analytic_text = false;
        self.surface_gui_unretained = false;
        let mut frames: Vec<CanvasDrawFrame<'_>> =
            empty_buffer(std::mem::take(&mut self.canvas_draw_frames));
        let mut instances = std::mem::take(&mut self.canvas_draw_instances);
        instances.clear();
        let result = (|| {
            frames.push(
                self.prepare_canvas_frame(*scene, mvp, clip, opacity, layering, viewport, stats)?,
            );
            // A stable fallback keeps drawing the same colour. A transition
            // to or from a custom paint changes its lanes and can affect
            // pixels outside publication damage, as can atlas admission.
            if damage.is_some_and(|region| region.indices.is_some())
                && (!self.root_paint_ready()
                    || self
                        .gui_batch_cache
                        .get(&scene.canvas.selection)
                        .is_some_and(|cache| {
                            !cache.paints.is_empty() && cache.paints.lanes_changed()
                        }))
            {
                self.device
                    .borrow_mut()
                    .expand_frame_region(&super::super::service::BACKGROUND)?;
                damage = None;
            }

            if let Some(group) = group {
                let frame = frames.last_mut().expect("root frame");
                frame.ops.retain(|op| op.layer() == group);
            }
            while let Some(frame) = frames.last_mut() {
                let Some(op) = frame.ops.get(frame.next).cloned() else {
                    let frame = frames.pop().expect("completed Canvas frame");
                    self.surface_paint
                        .entry(frame.scene.canvas.selection)
                        .or_default()
                        .drawn(frame.scene.canvas.paint_revision, frame.clip, frame.opacity);
                    self.finish_canvas(frame.scene.canvas.selection, frame.replayed);
                    self.inclusions
                        .record(frame.scene.canvas.selection, frame.scene.publication.id);
                    self.inclusions.active.stale_image |= frame.stale_parent;
                    self.surface_ops.push(frame.ops);
                    continue;
                };
                frame.next += 1;
                // A GUI range can span multiple entries, so the existing
                // per-piece damage filter handles it. Standalone analytic
                // primitives have exactly one paint-list index.
                if let SurfaceOp::Primitive(index, _, _) = &op
                    && let Some(indices) = damage.and_then(|region| region.indices)
                    && indices.binary_search(index).is_err()
                {
                    continue;
                }
                self.device.borrow_mut().set_surface_double_sided(true)?;
                if frame.scene.canvas.selection == scene.canvas.selection {
                    self.device.borrow_mut().set_surface_owner(
                        op.layer()
                            .checked_add(1)
                            .ok_or(RenderError::UnavailableOutput)?,
                    )?;
                }
                let coordinate = frame
                    .scene
                    .canvas
                    .layer_offset(op.layer())
                    .ok_or(RenderError::UnavailableOutput)?;
                let mvp = frame.layering.layer_mvp(&frame.mvp, coordinate);
                let presentation = frame.presentation.layer(coordinate);
                let entry_index = match &op {
                    SurfaceOp::Gui(_, _, i)
                    | SurfaceOp::Primitive(i, _, _)
                    | SurfaceOp::Attachment(i, _) => *i,
                };
                let space = frame.scene.canvas.entries[entry_index].space();
                let local_clip = space.map_or(frame.clip, |s| s.inverse.bounds(frame.clip));
                let local_damage =
                    damage.map(|d| space.map_or(d.clip, |s| s.inverse.bounds(d.clip)));
                let polygon = super::clipping::in_space(
                    space.map(|s| s.as_ref()),
                    frame.clip,
                    frame.polygon.as_deref(),
                );
                let plane = mvp;
                let mut presentation = presentation;
                let mvp = if let Some(space) = space {
                    let transform = space.affine.matrix();
                    presentation.content =
                        ipp_core::math::multiply(presentation.content, transform);
                    ipp_core::math::multiply(mvp, transform)
                } else {
                    mvp
                };
                if let SurfaceOp::Attachment(index, _) = op {
                    if index == 0
                        && self
                            .fullscreen_camera
                            .is_some_and(|camera| camera.root == frame.scene.canvas.selection)
                    {
                        continue;
                    }
                    match canvas_attachment(&frame.scene, index, plane, frame.clip, frame.opacity)?
                    {
                        Some(CanvasChild::Canvas {
                            scene,
                            mvp,
                            clip,
                            opacity,
                            mapping,
                        }) => {
                            let polygon = super::clipping::child_polygon(polygon, &mapping);
                            self.device.borrow_mut().set_canvas_clip(&[]);
                            if polygon.is_none()
                                && self.draw_cached_canvas(&scene, &mvp, clip, opacity, stats)?
                            {
                                continue;
                            }
                            let mut frame = self.prepare_canvas_frame(
                                scene,
                                mvp,
                                clip,
                                opacity,
                                CanvasLayering::FLAT,
                                viewport,
                                stats,
                            )?;
                            frame.polygon = polygon;
                            frames.push(frame);
                        }
                        Some(CanvasChild::Camera {
                            selection,
                            mvp,
                            extent,
                            clip,
                            opacity,
                            mapping,
                        }) => {
                            let polygon = super::clipping::child_polygon(polygon, &mapping);
                            let batches = polygon.as_deref().map(super::clipping::batches);
                            let empty = Vec::new();
                            for planes in batches.as_deref().unwrap_or(std::slice::from_ref(&empty))
                            {
                                self.device.borrow_mut().set_canvas_clip(planes);
                                self.draw_camera_image(
                                    selection, mvp, extent, clip, opacity, stats,
                                )?;
                            }
                        }
                        None => {}
                    }
                    continue;
                }
                let batches = polygon.as_deref().map(super::clipping::batches);
                let no_clip = Vec::new();
                for planes in batches.as_deref().unwrap_or(std::slice::from_ref(&no_clip)) {
                    self.device.borrow_mut().set_canvas_clip(planes);
                    match &op {
                        SurfaceOp::Gui(range, _, _) => self.draw_gui_work(
                            frame.scene.canvas.selection,
                            range.clone(),
                            local_clip,
                            local_damage,
                            &mvp,
                            &presentation,
                            stats,
                        )?,
                        SurfaceOp::Primitive(index, clip, _) => {
                            if let Some(primitive) = frame.scene.primitive(*index) {
                                self.draw_surface_primitive(
                                    &PrimitiveScene {
                                        host: frame.scene.host,
                                        publication: frame.scene.publication.id,
                                        world: frame.scene.publication.world,
                                        selection: Some(frame.scene.canvas.selection),
                                        plane: None,
                                        presentation: Some(&presentation),
                                    },
                                    primitive,
                                    *clip,
                                    frame.paint.entry(frame.scene.replaced(*index)),
                                    |limit| {
                                        // Damage indices select individual entries. Multiple
                                        // polygon passes must replay each entry independently.
                                        if damage.is_some_and(|region| region.indices.is_some())
                                            || polygon.is_some()
                                        {
                                            None
                                        } else {
                                            frame.take_analytic_group(*index, *clip, limit)
                                        }
                                    },
                                    &mvp,
                                    stats,
                                    &mut instances,
                                )?;
                            }
                        }
                        SurfaceOp::Attachment(..) => {
                            unreachable!("attachments enter their own frame")
                        }
                    }
                }
            }
            Ok(())
        })();
        self.canvas_draw_frames = empty_buffer(frames);
        self.canvas_draw_instances = instances;
        self.device.borrow_mut().set_canvas_clip(&[]);
        let restored = self.device.borrow_mut().set_surface_double_sided(false);
        result.and(restored)
    }

    pub(in crate::services::render) fn root_paint_ready(&self) -> bool {
        self.surface_missing.is_empty()
            && !self.surface_gui_unretained
            && self.glyph_frame.misses == 0
            && self.glyph_frame.failures == 0
    }

    /// Both a direct draw and a cache's deferred coverage pass read these outlines.
    pub(in crate::services::render) fn prepare_canvas_font_curves(
        &mut self,
        scene: &CanvasScene<'_>,
    ) -> Result<(), RenderError> {
        let (revision, demand) = self
            .font_curve_demand
            .entry(scene.canvas.selection)
            .or_insert_with(|| (0, super::super::assets::font_curves::FontCurveDemand::new()));
        let unchanged = demand.publish(
            scene
                .canvas
                .entries
                .iter()
                .filter_map(|entry| match entry.as_ref() {
                    CanvasPaintEntry::Primitive {
                        primitive,
                        ..
                    } => Some(primitive),
                    _ => None,
                }),
            |key| scene.resource(key),
            *revision == scene.canvas.paint_revision,
            self.glyph_atlas.frame(),
        )?;
        *revision = scene.canvas.paint_revision;
        if !unchanged && let Some(cache) = self.gui_batch_cache.get_mut(&scene.canvas.selection) {
            cache.prepared = None;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_canvas_frame<'a>(
        &mut self,
        scene: CanvasScene<'a>,
        mvp: [f32; 16],
        clip: CanvasClip,
        opacity: f32,
        layering: CanvasLayering,
        viewport: ipp_core::WorldViewport,
        stats: &mut RenderFrameWork,
    ) -> Result<CanvasDrawFrame<'a>, RenderError> {
        let paint = self
            .surface_paint
            .entry(scene.canvas.selection)
            .or_default()
            .paint(
                scene.canvas.paint_revision,
                scene
                    .canvas
                    .paint_changes
                    .as_ref()
                    .map(|changes| changes.base),
                clip,
                opacity,
            );
        self.prepare_canvas_font_curves(&scene)?;
        let mut ops = self.surface_ops.pop().unwrap_or_default();
        ops.clear();
        if self.analytic_surface.is_none() {
            self.glyph_atlas.begin_publication();
        }
        let eligible = self.analytic_surface.is_none()
            && paint.reusable
            && layering.spacing == 0.
            && scene.canvas.paints.is_empty();
        let prepared = self
            .gui_batch_cache
            .get(&scene.canvas.selection)
            .and_then(|cache| cache.prepared.as_ref())
            .filter(|p| {
                eligible
                    && p.mvp == mvp
                    && p.viewport == viewport
                    && p.atlas_generation == self.glyph_atlas.residency_generation()
                    && p.inputs.unchanged(scene.canvas)
            });
        let replayed = prepared.is_some();
        if let Some(prepared) = prepared {
            ops.extend_from_slice(&prepared.ops);
        } else {
            if self.analytic_surface.is_none() {
                self.prepare_glyph_demand(&scene, mvp, layering, viewport, clip, paint);
                self.populate_glyph_misses(&scene)?;
            }
            self.prepare_gui_work(&scene, paint, &mut ops, stats, clip)?;
            // The operations already follow logical painter order. Stable sorting
            // moves only separated planes; depth ties retain their interleaving.
            if ops
                .iter()
                .any(|op| scene.canvas.layer_offset(op.layer()).is_none())
            {
                return Err(RenderError::UnavailableOutput);
            }
            if layering.spacing != 0.0 {
                let depth = |op: &SurfaceOp| {
                    layering.view_depth(
                        scene
                            .canvas
                            .layer_offset(op.layer())
                            .expect("validated current plane"),
                    )
                };
                self.surface_sorted.clear();
                self.surface_sorted.extend(ops.iter().cloned().enumerate());
                self.surface_sorted
                    .sort_unstable_by(|(left_index, left), (right_index, right)| {
                        depth(right)
                            .total_cmp(&depth(left))
                            .then_with(|| left_index.cmp(right_index))
                    });
                ops.clear();
                ops.extend(self.surface_sorted.drain(..).map(|(_, op)| op));
            }
            if eligible
                && !self.surface_gui_unretained
                && !ops.is_empty()
                && ops.iter().all(|op| matches!(op, SurfaceOp::Gui(..)))
                && let Some(cache) = self.gui_batch_cache.get_mut(&scene.canvas.selection)
            {
                cache.prepared = Some(PreparedGui {
                    inputs: CanvasInputs::new(scene.canvas),
                    mvp,
                    viewport,
                    atlas_generation: self.glyph_atlas.residency_generation(),
                    ops: ops.clone(),
                });
            }
        }
        Ok(CanvasDrawFrame {
            replayed,
            polygon: None,
            scene,
            mvp,
            clip,
            opacity,
            layering,
            paint,
            ops,
            next: 0,
            stale_parent: std::mem::take(&mut self.inclusions.active.stale_image),
            presentation: self
                .canvas_presentations
                .get(&scene.canvas.selection)
                .cloned()
                .unwrap_or_else(|| {
                    std::sync::Arc::new(super::presentation::CanvasPresentation::root(0))
                }),
        })
    }

    /// Create the shared Surface path program on first use.
    pub(in crate::services::render) fn prepare_surface_program(
        &mut self,
    ) -> Result<(), RenderError> {
        if self.surface_program.is_none() {
            self.surface_program = Some(self.device.borrow_mut().create_program(
                crate::services::render::embedded_shader!("shaders/surface.vert"),
                crate::services::render::embedded_shader!("shaders/surface.frag"),
            )?);
        }

        Ok(())
    }

    /// Draw one text, drawing or bitmap primitive that is not retained GUI work.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::services::render) fn draw_surface_primitive<'a>(
        &mut self,
        scene: &PrimitiveScene<'_>,
        primitive: &'a CanvasPrimitive,
        clip: CanvasClip,
        paint: SurfacePaint,
        take_analytic_group: impl FnOnce(usize) -> Option<(CanvasScene<'a>, std::ops::Range<usize>)>,
        mvp: &[f32; 16],
        stats: &mut RenderFrameWork,
        instances: &mut Vec<SurfacePathInstance>,
    ) -> Result<(), RenderError> {
        use ipp_core::services::asset_management::Asset as _;

        let mut adjusted = *primitive.style();
        adjusted.opacity *= paint.opacity;
        let style = &adjusted;
        match primitive {
            CanvasPrimitive::Glyphs {
                style: _,
                font,
                font_size,
                glyphs,
            } => {
                let Some(data) = scene
                    .resource(*font)
                    .and_then(|resource| resource.data())
                    .and_then(|asset| {
                        asset
                            .as_any()
                            .downcast_ref::<super::super::assets::surface_resources::GlFontData<D>>(
                            )
                    })
                else {
                    stats.failed_draw();
                    self.surface_missing.push(*font);
                    self.surface_missing_draws += 1;
                    return Ok(());
                };

                // Atlas-drawn runs are GUI work. This run draws analytically.
                self.surface_analytic_text = true;

                let Some(atlas) = data.curves.borrow().atlas.clone() else {
                    // A font without curves has no path; one whose GPU
                    // data was released is not resident yet.
                    if data.graphics_ready() == Some(false) || data.curves.borrow().failed() {
                        stats.failed_draw();
                        self.surface_missing_draws += 1;
                        self.surface_missing.push(*font);
                    }
                    return Ok(());
                };

                let failed = data.curves.borrow().failed();
                if failed
                    && glyphs.iter().any(|glyph| {
                        !atlas.ranges.contains_key(&glyph.glyph_id)
                            && data
                                .font
                                .glyph(glyph.glyph_id)
                                .is_some_and(|glyph| !glyph.contours.is_empty())
                    })
                {
                    stats.failed_draw();
                    self.surface_missing_draws += 1;
                    self.surface_missing.push(*font);
                }

                if self.surface_instance_program.is_none() {
                    self.surface_instance_program = Some(self.device.borrow_mut().create_program(
                        crate::services::render::embedded_shader!("shaders/surface_instanced.vert"),
                        crate::services::render::embedded_shader!("shaders/surface.frag"),
                    )?);
                }

                let device = &self.device;
                let cache = if let Some(key) = scene.plane {
                    &mut self
                        .plot_plane_caches
                        .get_mut(&key)
                        .expect("prepared plane cache")
                        .glyphs
                } else {
                    self.analytic_glyphs
                        .entry(scene.selection.expect("Canvas selection"))
                        .or_insert_with(|| {
                            super::super::retained::analytic_glyphs::AnalyticGlyphCache::new(
                                device.clone(),
                            )
                        })
                };

                // A failed atlas can contain only some paths. Keep one draw
                // per run in that case to report each missing resource.
                let group = if failed {
                    None
                } else {
                    take_analytic_group(cache.group_limit(CANVAS_SURFACE, style.identity))
                };
                let count = group.as_ref().map_or(1, |(_, indices)| indices.len());
                let runs = (0..count).map(|i| {
                    let (style, size, glyphs, paint) = if let Some((canvas, indices)) = &group {
                        let at = indices.start + i;
                        let Some(CanvasPrimitive::Glyphs {
                            style,
                            font_size,
                            glyphs,
                            ..
                        }) = canvas.primitive(at)
                        else {
                            unreachable!("consecutive analytic runs");
                        };

                        let mut style = *style;
                        style.opacity *= paint.opacity;
                        (style, *font_size, glyphs, paint.entry(canvas.replaced(at)))
                    } else {
                        (*style, *font_size, glyphs, paint)
                    };
                    (
                        AnalyticGlyphRun {
                            entity: CANVAS_SURFACE,
                            style,
                            clip,
                            font_key: *font,
                            layout: atlas.generation,
                            font_size: size,
                            glyphs,
                        },
                        paint,
                    )
                });

                let build = |instances: &mut Vec<SurfacePathInstance>,
                             run: &AnalyticGlyphRun<'_>| {
                    let style = &run.style;
                    let unit = run.font_size / data.font.units_per_em() as f32;
                    for glyph in run.glyphs {
                        let Some(&range) = atlas.ranges.get(&glyph.glyph_id) else {
                            continue;
                        };
                        if range.curve_range[1] == 0 {
                            continue;
                        }
                        let bounds = data
                            .glyph_bounds(glyph.glyph_id)
                            .expect("packed glyph bounds");
                        if !super::super::retained::glyph_atlas::glyph_intersects_clip(
                            style, glyph, bounds, unit, clip,
                        ) {
                            continue;
                        }
                        let tint = style.glyph_tint(glyph);
                        let color = [tint[0], tint[1], tint[2], tint[3] * style.opacity];
                        let placement = [
                            style.position[0] + glyph.position[0] * style.scale[0],
                            style.position[1] + glyph.position[1] * style.scale[1],
                            style.scale[0] * unit,
                            style.scale[1] * unit,
                        ];
                        instances.push(SurfacePathInstance {
                            bounds,
                            placement,
                            color,
                            descriptor: range,
                        });
                    }
                };

                let program = self.surface_instance_program.as_ref().unwrap();
                upload_intersection(
                    self.analytic_surface.as_ref(),
                    &mut *self.device.borrow_mut(),
                    program,
                )?;
                cache.draw_runs(program, atlas.path(), runs, mvp, instances, build, stats)?;
            }
            CanvasPrimitive::Path {
                path,
                paint: authored_paint,
                ..
            } => {
                if path.is_empty() {
                    return Ok(());
                }
                let stroke = path.is_stroke();
                let fill = path.is_fill();
                if fill && self.fill_program.is_none() {
                    self.fill_program = Some(self.device.borrow_mut().create_program(
                        crate::services::render::embedded_shader!("shaders/surface.vert"),
                        crate::services::render::embedded_shader!("shaders/surface_fill.frag"),
                    )?);
                }
                if stroke && self.stroke_program.is_none() {
                    self.stroke_program = Some(self.device.borrow_mut().create_program(
                        crate::services::render::embedded_shader!("shaders/surface.vert"),
                        crate::services::render::embedded_shader!("shaders/surface_stroke.frag"),
                    )?);
                }
                let (data, uploaded) = self.generated_paths.get(
                    (scene.world, style.identity, scene.plane.map(|key| key.2)),
                    path,
                )?;
                stats.uploaded(uploaded);
                let mut color = [
                    style.color[0],
                    style.color[1],
                    style.color[2],
                    style.color[3] * style.opacity,
                ];
                let placement = [
                    style.position[0],
                    style.position[1],
                    style.scale[0],
                    style.scale[1],
                ];
                let painted = scene.selection.and_then(|output| {
                    let cache = self.gui_batch_cache.get(&output)?;
                    let lanes = cache.paints.lanes((*authored_paint)?)?;
                    Some((output, lanes))
                });
                let program = if let Some((output, lanes)) = painted {
                    let cache = self
                        .gui_batch_cache
                        .get(&output)
                        .expect("prepared Canvas paints");
                    let program = self.canvas_paints.prepare_path_draw(
                        &mut self.device.borrow_mut(),
                        output,
                        &cache.paints,
                        if fill {
                            2
                        } else {
                            usize::from(stroke)
                        },
                    )?;
                    if let Some(program) = program {
                        if let Some(context) = scene.presentation.filter(|p| p.features & 64 != 0) {
                            context.upload(&mut *self.device.borrow_mut(), program)?;
                        }
                        color[3] = style.color[3];
                        self.device.borrow_mut().set_surface_paint(
                            program,
                            [
                                lanes.slot as f32,
                                lanes.block as f32,
                                style.opacity,
                                u8::from(path.overlapping_contours()) as f32,
                            ],
                        )?;
                        program
                    } else {
                        if fill {
                            self.fill_program.as_ref().expect("fill program")
                        } else if stroke {
                            self.stroke_program.as_ref().expect("stroke program")
                        } else {
                            self.surface_program.as_ref().expect("shared path program")
                        }
                    }
                } else {
                    if fill {
                        self.fill_program.as_ref().expect("fill program")
                    } else if stroke {
                        self.stroke_program.as_ref().expect("stroke program")
                    } else {
                        self.surface_program.as_ref().expect("shared path program")
                    }
                };
                upload_intersection(
                    self.analytic_surface.as_ref(),
                    &mut *self.device.borrow_mut(),
                    program,
                )?;
                self.device.borrow_mut().draw_surface_path(
                    program,
                    data.gpu.as_ref().expect("live generated path"),
                    &path.bounds,
                    data.descriptor,
                    mvp,
                    &placement,
                    &clip,
                    &color,
                    u32::from(matches!(
                        path.fill_rule,
                        ipp_core::services::asset_management::formats::drawing::FillRule::EvenOdd
                    )),
                )?;
                stats.draw(2);
            }
            CanvasPrimitive::Drawing {
                style: _,
                drawing,
            } => {
                let Some(data) = scene
                    .resource(*drawing)
                    .and_then(|resource| resource.data())
                    .and_then(|asset| {
                        asset
                            .as_any()
                            .downcast_ref::<super::super::assets::surface_resources::GlDrawingData<D>>()
                    })
                else {
                    stats.failed_draw();
                    self.surface_missing.push(*drawing);
                    self.surface_missing_draws += 1;
                    return Ok(());
                };
                let placement = [
                    style.position[0],
                    style.position[1],
                    style.scale[0],
                    style.scale[1],
                ];
                let Some(path) = data.path.as_ref() else {
                    if data.graphics_ready() == Some(false) {
                        self.surface_missing.push(*drawing);
                    }
                    return Ok(());
                };
                for (i, (layer, &range)) in
                    data.drawing.layers().iter().zip(&data.ranges).enumerate()
                {
                    if range.curve_range[1] == 0 {
                        continue;
                    }
                    let layer_rgb = [
                        srgb(layer.color[0]),
                        srgb(layer.color[1]),
                        srgb(layer.color[2]),
                    ];
                    let alpha = f32::from(layer.color[3]) / 255.0;
                    let color = [
                        style.color[0] * layer_rgb[0],
                        style.color[1] * layer_rgb[1],
                        style.color[2] * layer_rgb[2],
                        style.color[3] * style.opacity * alpha,
                    ];
                    let fill_rule = u32::from(matches!(
                        layer.fill_rule,
                        ipp_core::services::asset_management::formats::drawing::FillRule::EvenOdd
                    ));
                    let bounds = data
                        .layer_bounds
                        .get(i)
                        .copied()
                        .unwrap_or_else(|| data.drawing.bounds());
                    let program = self.surface_program.as_ref().unwrap();
                    upload_intersection(
                        self.analytic_surface.as_ref(),
                        &mut *self.device.borrow_mut(),
                        program,
                    )?;
                    self.device.borrow_mut().draw_surface_path(
                        program, path, &bounds, range, mvp, &placement, &clip, &color, fill_rule,
                    )?;
                    stats.draw(2);
                }
            }
            CanvasPrimitive::Bitmap {
                style: _,
                bitmap,
                size,
            } => {
                let Some(texture) = scene
                    .resource(*bitmap)
                    .and_then(|resource| resource.data())
                    .and_then(|asset| asset.as_any().downcast_ref::<GlTextureData<D>>())
                    .and_then(|data| data.gpu.as_ref())
                else {
                    stats.failed_draw();
                    self.surface_missing.push(*bitmap);
                    self.surface_missing_draws += 1;
                    return Ok(());
                };
                if self.surface_bitmap_program.is_none() {
                    self.surface_bitmap_program = Some(self.device.borrow_mut().create_program(
                        crate::services::render::embedded_shader!("shaders/surface_bitmap.vert"),
                        crate::services::render::embedded_shader!("shaders/surface_bitmap.frag"),
                    )?);
                }
                let program = self.surface_bitmap_program.as_ref().unwrap();
                upload_intersection(
                    self.analytic_surface.as_ref(),
                    &mut *self.device.borrow_mut(),
                    program,
                )?;
                let placement = [
                    style.position[0],
                    style.position[1],
                    size[0] * style.scale[0],
                    size[1] * style.scale[1],
                ];
                let color = [
                    style.color[0],
                    style.color[1],
                    style.color[2],
                    style.color[3] * style.opacity,
                ];
                self.device
                    .borrow_mut()
                    .draw_surface_bitmap(program, texture, mvp, &placement, &clip, &color)?;
                stats.draw(2);
            }
            CanvasPrimitive::Html {
                image,
                size,
                ..
            } => {
                let texture = image
                    .filter(|image| {
                        scene
                            .host
                            .publication_web_image(scene.publication, *image)
                            .is_some()
                    })
                    .and_then(|image| self.web_images.texture(image));
                let Some(texture) = texture else {
                    stats.failed_draw();
                    self.surface_missing_draws += 1;
                    self.inclusions.active.stale_image = true;
                    return Ok(());
                };
                if self.surface_bitmap_program.is_none() {
                    self.surface_bitmap_program = Some(self.device.borrow_mut().create_program(
                        crate::services::render::embedded_shader!("shaders/surface_bitmap.vert"),
                        crate::services::render::embedded_shader!("shaders/surface_bitmap.frag"),
                    )?);
                }
                let placement = [
                    style.position[0],
                    style.position[1],
                    size[0] * style.scale[0],
                    size[1] * style.scale[1],
                ];
                let color = [
                    style.color[0],
                    style.color[1],
                    style.color[2],
                    style.color[3] * style.opacity,
                ];
                upload_intersection(
                    self.analytic_surface.as_ref(),
                    &mut *self.device.borrow_mut(),
                    self.surface_bitmap_program
                        .as_ref()
                        .expect("bitmap program"),
                )?;
                self.device.borrow_mut().draw_surface_bitmap(
                    self.surface_bitmap_program
                        .as_ref()
                        .expect("bitmap program"),
                    texture,
                    mvp,
                    &placement,
                    &clip,
                    &color,
                )?;
                stats.draw(2);
            }
            CanvasPrimitive::Box {
                ..
            } => {
                stats.failed_draw();
            }
        }

        Ok(())
    }

    /// Collect the Surface's retained GUI work in painter order and commit it to the
    /// Surface's storage.
    ///
    /// Boxes and text runs whose atlas entries are all resident become retained
    /// batches; consecutive batches of one layer form one [`SurfaceOp::Gui`]
    /// range whatever their clips, which draws its shapes and then its glyphs in the
    /// [GUI draw order](super::super::retained::draw_order). Painter order groups each
    /// layer, so a canvas with layers adds one batch and range boundary per layer,
    /// whatever the spacing, and a spacing change keeps every batch. Every other
    /// visible primitive becomes a [`SurfaceOp::Primitive`].
    ///
    /// When the Surface has no usable storage after a recoverable allocation or write
    /// failure, or while it backs off from one, its boxes are skipped for the frame and
    /// counted as one failed draw, its text draws analytically and
    /// `surface_gui_unretained` is set. Other Surfaces and the rest of the frame are
    /// unaffected.
    fn prepare_gui_work(
        &mut self,
        scene: &CanvasScene<'_>,
        mut paint: super::super::retained::surface_paint::SurfacePaint,
        ops: &mut Vec<SurfaceOp>,
        stats: &mut RenderFrameWork,
        parent_clip: CanvasClip,
    ) -> Result<(), RenderError> {
        let device = &self.device;
        let cache = self
            .gui_batch_cache
            .entry(scene.canvas.selection)
            .or_insert_with(|| {
                super::super::retained::shape_batches::GuiBatchRenderCache::new(device.clone())
            });
        cache.set_analytic(self.analytic_surface.is_some());
        let mut glyphs = if self.analytic_surface.is_none() {
            self.glyph_batch_cache.get_mut(&scene.canvas.selection)
        } else {
            None
        };
        cache.begin_surface(CANVAS_SURFACE);

        // Custom paints take their slots and parameter blocks before the boxes that
        // name them are hashed; changed lanes rehash every box of the canvas.
        if !scene.canvas.paints.is_empty() || !cache.paints.is_empty() {
            let output = scene.canvas.selection;
            let programs = &mut self.canvas_paints;
            let fallbacks = &mut self.canvas_paint_fallbacks;
            cache.paints.prepare(
                &scene.canvas.paints,
                |instance| admit_paint::<D>(programs, instance, |key| scene.resource(key)),
                |instance, reason| record_paint_fallback(fallbacks, output, instance, reason),
            );
            fallbacks.retain(|(fallback, entity), _| {
                *fallback != output
                    || scene
                        .canvas
                        .paints
                        .iter()
                        .any(|instance| instance.target.entity == *entity)
            });
            if cache.paints.lanes_changed() {
                paint.invalidate();
            }
        }

        let mut boxes: Vec<(&CanvasPrimitive, CanvasClip, SurfacePaint)> =
            empty_buffer(std::mem::take(&mut self.canvas_boxes));
        let mut gui_start = 0;
        let mut layer = 0;
        let mut space_entry = 0;
        for (index, entry) in scene.canvas.entries.iter().enumerate() {
            if entry.layer() != layer || entry.space() != scene.canvas.entries[space_entry].space()
            {
                cache.push_boxes(&boxes, stats);
                boxes.clear();
                if cache.piece_count() > gui_start {
                    ops.push(SurfaceOp::Gui(
                        gui_start..cache.piece_count(),
                        layer,
                        space_entry,
                    ));
                    gui_start = cache.piece_count();
                }
                layer = entry.layer();
                space_entry = index;
            }
            let CanvasPaintEntry::Primitive {
                primitive,
                ..
            } = entry.as_ref()
            else {
                cache.push_boxes(&boxes, stats);
                boxes.clear();
                if cache.piece_count() > gui_start {
                    ops.push(SurfaceOp::Gui(
                        gui_start..cache.piece_count(),
                        layer,
                        space_entry,
                    ));
                    gui_start = cache.piece_count();
                }
                ops.push(SurfaceOp::Attachment(index, layer));
                continue;
            };
            // Intersect the per-primitive clip with the root content rectangle
            // on every path. An empty intersection suppresses the primitive:
            // no draw call, no triangles, no effect on painter order or depth.
            let Some(clip) = effective_clip(
                primitive.style(),
                entry
                    .space()
                    .map_or(parent_clip, |s| s.inverse.bounds(parent_clip)),
            ) else {
                continue;
            };

            match primitive {
                CanvasPrimitive::Box {
                    size,
                    ..
                } => {
                    // The clip above is already non-empty; this re-check guards the
                    // device against invalid box dimensions in hand-built submissions.
                    if size.iter().all(|value| value.is_finite() && *value > 0.0) {
                        boxes.push((primitive, clip, paint.entry(scene.replaced(index))));
                    }
                    continue;
                }
                CanvasPrimitive::Glyphs {
                    style,
                    font,
                    font_size,
                    glyphs: run_glyphs,
                } => {
                    let data = scene
                        .resource(*font)
                        .and_then(|resource| resource.data())
                        .and_then(|asset| {
                            asset
                                .as_any()
                                .downcast_ref::<super::super::assets::surface_resources::GlFontData<D>>()
                        });
                    if let (Some(data), Some(glyphs)) = (data, glyphs.as_deref_mut()) {
                        let mut adjusted = *style;
                        adjusted.opacity *= paint.opacity;
                        let style = &adjusted;
                        let run = super::super::retained::glyph_atlas::TextRun {
                            entity: CANVAS_SURFACE,
                            style,
                            clip,
                            font_key: *font,
                            font_size: *font_size,
                            units_per_em: data.font.units_per_em(),
                            glyphs: run_glyphs,
                        };
                        if glyphs.prepare_text_run(&self.glyph_atlas, &run, stats) {
                            cache.push_boxes(&boxes, stats);
                            boxes.clear();
                            cache.push_glyphs(glyphs.run_pieces(CANVAS_SURFACE, style.identity));
                            continue;
                        }
                    }
                }
                _ => {}
            }

            // Any other primitive ends the current GUI range.
            cache.push_boxes(&boxes, stats);
            boxes.clear();
            if cache.piece_count() > gui_start {
                ops.push(SurfaceOp::Gui(
                    gui_start..cache.piece_count(),
                    layer,
                    space_entry,
                ));
                gui_start = cache.piece_count();
            }
            ops.push(SurfaceOp::Primitive(index, clip, layer));
        }

        cache.push_boxes(&boxes, stats);
        if cache.piece_count() > gui_start {
            ops.push(SurfaceOp::Gui(
                gui_start..cache.piece_count(),
                layer,
                space_entry,
            ));
        }

        self.canvas_boxes = empty_buffer(boxes);
        let glyphs = glyphs.as_deref();
        let committed = cache.commit_surface(
            |identity, batch| {
                glyphs.map_or(&[], |glyphs| {
                    glyphs.batch_records(CANVAS_SURFACE, identity, batch)
                })
            },
            stats,
        )?;
        if committed {
            return Ok(());
        }

        self.surface_gui_unretained = true;
        stats.failed_draw();
        ops.clear();
        for (index, entry) in scene.canvas.entries.iter().enumerate() {
            let CanvasPaintEntry::Primitive {
                primitive,
                ..
            } = entry.as_ref()
            else {
                ops.push(SurfaceOp::Attachment(index, entry.layer()));
                continue;
            };
            let Some(clip) = effective_clip(
                primitive.style(),
                entry
                    .space()
                    .map_or(parent_clip, |s| s.inverse.bounds(parent_clip)),
            ) else {
                continue;
            };

            if !matches!(primitive, CanvasPrimitive::Box { .. }) {
                ops.push(SurfaceOp::Primitive(index, clip, entry.layer()));
            }
        }

        Ok(())
    }

    /// Draw committed GUI batches `range` of the current Surface, within the canvas
    /// content rectangle `clip`: shapes through the canvas program, holding the
    /// Surface's paint parameter blocks, and glyphs through the glyph program.
    #[allow(clippy::too_many_arguments)]
    fn draw_gui_work(
        &mut self,
        output: ipp_core::OutputRef,
        range: std::ops::Range<usize>,
        clip: CanvasClip,
        damage: Option<CanvasClip>,
        mvp: &[f32; 16],
        presentation: &super::presentation::CanvasPresentation,
        stats: &mut RenderFrameWork,
    ) -> Result<(), RenderError> {
        let Some(cache) = self.gui_batch_cache.get_mut(&output) else {
            return Ok(());
        };
        if self.gui_glyph_program.is_none() {
            self.gui_glyph_program = Some(self.device.borrow_mut().create_program(
                crate::services::render::embedded_shader!("shaders/surface_glyph.vert"),
                crate::services::render::embedded_shader!("shaders/surface_glyph.frag"),
            )?);
        }
        let shapes = self.canvas_paints.prepare_draw(
            &mut self.device.borrow_mut(),
            output,
            &cache.paints,
        )?;
        if presentation.features & 64 != 0 {
            presentation.upload(&mut *self.device.borrow_mut(), shapes)?;
        }
        let glyphs = self
            .gui_glyph_program
            .as_ref()
            .expect("glyph program created above");
        upload_intersection(
            self.analytic_surface.as_ref(),
            &mut *self.device.borrow_mut(),
            shapes,
        )?;
        let atlas = &self.glyph_atlas;
        cache.draw_pieces_region(
            shapes,
            glyphs,
            range,
            clip,
            damage,
            |page| atlas.page_texture(page),
            mvp,
            stats,
        )
    }

    /// Canvas entities whose custom paint draws their colour, with the reason, by
    /// canvas output and entity, separate from semantic World outcomes.
    pub fn canvas_paint_diagnostics(
        &self,
    ) -> &std::collections::BTreeMap<
        (ipp_core::OutputRef, ipp_core::EntityId),
        super::paint::CanvasPaintFallback,
    > {
        &self.canvas_paint_fallbacks
    }

    /// Canvas programs built so far, each after a paint entered a slot or the
    /// context was replaced.
    pub fn canvas_program_builds(&self) -> u32 {
        self.canvas_paints.builds()
    }

    fn prepare_glyph_demand(
        &mut self,
        scene: &CanvasScene<'_>,
        mvp: [f32; 16],
        layering: CanvasLayering,
        viewport: ipp_core::WorldViewport,
        clip: CanvasClip,
        paint: SurfacePaint,
    ) {
        use super::super::retained::glyph_atlas::{TextRun, projected_glyph_height};
        let atlas = &mut self.glyph_atlas;
        let work = &mut self.glyph_frame;
        let cache = self
            .glyph_batch_cache
            .entry(scene.canvas.selection)
            .or_default();
        cache.begin_publication();
        for (index, entry) in scene.canvas.entries.iter().enumerate() {
            let CanvasPaintEntry::Primitive {
                primitive:
                    CanvasPrimitive::Glyphs {
                        style,
                        font,
                        font_size,
                        glyphs,
                    },
                ..
            } = entry.as_ref()
            else {
                continue;
            };
            let Some(clip) = effective_clip(
                style,
                entry.space().map_or(clip, |s| s.inverse.bounds(clip)),
            ) else {
                continue;
            };
            let Some(data) = scene
                .resource(*font)
                .and_then(|resource| resource.data())
                .and_then(|asset| {
                    asset
                        .as_any()
                        .downcast_ref::<super::super::assets::surface_resources::GlFontData<D>>()
                })
            else {
                continue;
            };
            let mut adjusted = *style;
            adjusted.opacity *= paint.opacity;
            let style = &adjusted;
            let run = TextRun {
                entity: CANVAS_SURFACE,
                style,
                clip,
                font_key: *font,
                font_size: *font_size,
                units_per_em: data.font.units_per_em(),
                glyphs,
            };
            let Some(coordinate) = scene.canvas.layer_offset(style.layer) else {
                continue;
            };
            let height = projected_glyph_height(
                &layering.layer_mvp(&mvp, coordinate),
                style.position,
                *font_size * style.scale[1],
                (viewport.width, viewport.height),
            );
            let bounds = |glyph_id: u32| {
                data.font
                    .glyph(glyph_id)
                    .filter(|glyph| !glyph.contours.is_empty())
                    .and_then(|_| data.glyph_bounds(glyph_id))
            };
            cache.publish_run(
                atlas,
                &run,
                paint.entry(scene.replaced(index)),
                height,
                bounds,
                work,
            );
        }
        cache.end_publication(atlas);
        atlas.release_if_unused();
    }

    /// Rasterize this frame's queued glyph misses before the main pass.
    ///
    /// Every slot is allocated first, then each atlas page is bound once and the host
    /// target restored once. Recoverable allocation or rasterization failures discard
    /// the entry, back the glyph off and keep its text analytic. Context loss, and any
    /// failure to restore the host target, fail the frame so recovery or the
    /// draw-failure path runs.
    pub(in crate::services::render) fn populate_glyph_misses(
        &mut self,
        scene: &CanvasScene<'_>,
    ) -> Result<(), RenderError> {
        let queue = self.glyph_population.take_queue(&mut self.glyph_frame);
        if queue.is_empty() {
            self.glyph_frame.restore_queue(queue);
            return Ok(());
        }

        // Native passes refine the per-glyph cost; WebGL keeps its estimate because
        // its draws execute in another process.
        #[cfg(not(target_arch = "wasm32"))]
        let started = std::time::Instant::now();
        let result = self.populate_glyphs(scene, &queue);
        #[cfg(not(target_arch = "wasm32"))]
        if result.is_ok() {
            self.glyph_population
                .record(queue.len(), started.elapsed().as_secs_f64() * 1e3);
        }

        self.glyph_frame.restore_queue(queue);
        result
    }

    fn populate_glyphs(
        &mut self,
        scene: &CanvasScene<'_>,
        queue: &[super::super::retained::glyph_atlas::GlyphKey],
    ) -> Result<(), RenderError> {
        #[cfg(feature = "instrumentation")]
        let _gpu_atlas = self.gpu_scope(
            super::super::gpu_profiling::RenderGpuScope::Atlas,
            None,
            None,
        );

        use ipp_render_scene::glyph_atlas::{GlyphDraw, GlyphRaster};

        if self.surface_program.is_none() {
            self.surface_program = Some(self.device.borrow_mut().create_program(
                crate::services::render::embedded_shader!("shaders/surface.vert"),
                crate::services::render::embedded_shader!("shaders/surface.frag"),
            )?);
        }

        // Allocate every slot before binding any page, so each page binds once.
        let mut planned = Vec::with_capacity(queue.len());
        for &key in queue {
            let Some(data) = scene
                .resource(key.font_key)
                .and_then(|resource| resource.data())
                .and_then(|asset| {
                    asset
                        .as_any()
                        .downcast_ref::<super::super::assets::surface_resources::GlFontData<D>>()
                })
            else {
                continue;
            };
            let Some(atlas) = data.curves.borrow().atlas.clone() else {
                continue;
            };
            let (Some(&range), Some(bounds)) = (
                atlas.ranges.get(&key.glyph_id),
                data.glyph_bounds(key.glyph_id),
            ) else {
                continue;
            };

            let raster = GlyphRaster::new(key, bounds, data.font.units_per_em());
            match raster.plan(&mut self.glyph_atlas, &(), (atlas, range, bounds)) {
                Ok(draw) => planned.push(draw),
                Err(error) => {
                    if let Err(lost) = self.glyph_population_failed(key, error) {
                        for glyph in &planned {
                            self.glyph_atlas.discard_population(glyph.key);
                        }
                        return Err(lost);
                    }
                }
            }
        }

        if planned.is_empty() {
            return Ok(());
        }

        let started = self.device.borrow_mut().set_surface_double_sided(true);
        if let Err(error) = started {
            let _ = self.device.borrow_mut().set_surface_double_sided(false);
            for glyph in &planned {
                self.glyph_atlas.discard_population(glyph.key);
            }
            return Err(error);
        }

        let page_dim = super::super::retained::glyph_atlas::ATLAS_PAGE_SIZE as f32;
        let atlas_mvp = [
            2.0 / page_dim,
            0.0,
            0.0,
            0.0,
            0.0,
            -2.0 / page_dim,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
            -1.0,
            1.0,
            0.0,
            1.0,
        ];
        let color = [1.0, 1.0, 1.0, 1.0];
        let program = self.surface_program.as_ref().unwrap();
        let mut outcomes = Vec::with_capacity(planned.len());
        let mut lost = false;

        'pages: for (page, group) in GlyphDraw::by_page(&mut planned) {
            let begun = match self.glyph_atlas.page_handle(page) {
                Some(handle) => self.device.borrow_mut().begin_glyph_atlas_page(handle),
                None => Err(RenderError::RenderDevice("glyph atlas page missing".into())),
            };
            for glyph in group {
                let (atlas, range, bounds) = &glyph.path;
                let drawn = begun.clone().and_then(|()| {
                    upload_intersection(
                        self.analytic_surface.as_ref(),
                        &mut *self.device.borrow_mut(),
                        program,
                    )?;
                    self.device.borrow_mut().draw_surface_path(
                        program,
                        atlas.path(),
                        bounds,
                        *range,
                        &atlas_mvp,
                        &glyph.placement(),
                        &glyph.rect,
                        &color,
                        0,
                    )
                });
                lost |= drawn == Err(RenderError::ContextLost);
                outcomes.push(drawn);
                if lost {
                    break 'pages;
                }
            }
        }

        // Restore the target even when beginning or drawing fails. GLES also reports
        // errors of earlier unchecked draws here, so a restore failure fails the frame.
        let restored = self.device.borrow_mut().end_glyph_atlas_page();
        let unset = self.device.borrow_mut().set_surface_double_sided(false);

        if lost
            || restored == Err(RenderError::ContextLost)
            || unset == Err(RenderError::ContextLost)
        {
            // Recovery clears the atlas; no unconfirmed entry may be sampled meanwhile.
            for glyph in &planned {
                self.glyph_atlas.discard_population(glyph.key);
            }
            return Err(RenderError::ContextLost);
        }

        if let Err(error) = restored {
            // A failed entry must never be sampled as populated coverage.
            for glyph in &planned {
                self.glyph_atlas.abandon_population(glyph.key);
            }
            return Err(error);
        }

        for (glyph, outcome) in planned.iter().zip(outcomes) {
            match outcome {
                Ok(()) => self.glyph_frame.populates += 1,
                Err(error) => self.glyph_population_failed(glyph.key, error)?,
            }
        }

        unset
    }

    /// Discard a failed glyph entry, then propagate context loss or count the failure.
    fn glyph_population_failed(
        &mut self,
        key: super::super::retained::glyph_atlas::GlyphKey,
        error: RenderError,
    ) -> Result<(), RenderError> {
        self.glyph_atlas.abandon_population(key);
        if error == RenderError::ContextLost {
            return Err(error);
        }

        self.glyph_frame.failures += 1;
        Ok(())
    }

    fn finish_canvas(&mut self, output: ipp_core::OutputRef, replayed: bool) {
        let live = &self.canvas_surface_submission;
        let submitted = super::super::retained::surface_paint::RetainedSurfaceSubmission {
            live,
            submitted: live,
        };
        if let Some(cache) = self.gui_batch_cache.get_mut(&output) {
            cache.finish_frame((!replayed).then_some(&submitted));
        }
        if let Some(cache) = self.analytic_glyphs.get_mut(&output) {
            cache.finish_frame((!replayed).then_some(&submitted));
        }
    }

    pub(in crate::services::render) fn publish_retained_surface_statistics(
        &mut self,
        statistics: &mut crate::RenderStatistics,
    ) {
        statistics.analytic_glyph_resident_bytes = self
            .analytic_glyphs
            .values()
            .map(|cache| cache.resident_bytes())
            .sum::<usize>()
            .min(u32::MAX as usize) as u32;
        statistics.gui_resident_bytes = self
            .gui_batch_cache
            .values()
            .map(|cache| cache.resident_bytes())
            .sum::<usize>()
            .min(u32::MAX as usize) as u32;
        self.glyph_frame.publish(statistics);
        let counts = self.surface_cache.counts();
        statistics.surface_cache_repaints = counts.repaints;
        statistics.surface_cache_reuses = counts.reuses;
        statistics.surface_cache_direct = counts.direct;
        statistics.surface_cache_fallbacks = counts.fallbacks;
        statistics.surface_cache_animated = counts.animated;
        statistics.surface_cache_allocations = counts.allocations;
        let (entries, bytes) = self.surface_cache.resident();
        statistics.surface_cache_entries = entries;
        statistics.surface_cache_resident_bytes = bytes;
        self.projected_statistics(statistics);
        statistics.glyph_page_retirements = self.glyph_atlas.take_retired_pages();
        statistics.glyph_pages = self.glyph_atlas.page_count();
        statistics.glyph_resident_bytes = self.glyph_atlas.resident_bytes();
    }
}

/// The slot and source of `instance`'s paint: its loaded, validated shader admitted
/// to the canvas program.
pub(in crate::services::render) fn admit_paint<'a, D: RenderDevice>(
    programs: &mut super::paint::CanvasPaintPrograms<D>,
    instance: &ipp_core::systems::canvas::CanvasPaintInstance,
    resource: impl FnOnce(
        ipp_core::services::asset_management::AssetKey,
    ) -> Option<&'a ipp_core::services::asset_management::AssetProvider>,
) -> Result<(u32, &'a super::paint::CanvasPaintSource), super::paint::CanvasPaintFallbackReason> {
    use super::paint::CanvasPaintFallbackReason;

    let shader = instance
        .shader
        .ok_or(CanvasPaintFallbackReason::Unavailable)?;
    let data = resource(shader)
        .and_then(|resource| resource.data())
        .and_then(|asset| {
            asset
                .as_any()
                .downcast_ref::<super::super::materials::shader_asset::GlShaderData<D>>()
        })
        .ok_or(CanvasPaintFallbackReason::Unavailable)?;
    let source = data
        .paint
        .as_ref()
        .ok_or(CanvasPaintFallbackReason::NotAPaint)?;
    if !data.paint_ready {
        return Err(CanvasPaintFallbackReason::Unavailable);
    }
    Ok((programs.admit(shader, source)?, source))
}

/// Retain `instance`'s fallback `reason`, logging it only when it changes, or clear
/// it when the instance paints.
pub(in crate::services::render) fn record_paint_fallback(
    fallbacks: &mut std::collections::BTreeMap<
        (ipp_core::OutputRef, ipp_core::EntityId),
        super::paint::CanvasPaintFallback,
    >,
    output: ipp_core::OutputRef,
    instance: &ipp_core::systems::canvas::CanvasPaintInstance,
    reason: Option<super::paint::CanvasPaintFallbackReason>,
) {
    let key = (output, instance.target.entity);
    let Some(reason) = reason else {
        fallbacks.remove(&key);
        return;
    };
    if fallbacks
        .get(&key)
        .is_some_and(|fallback| fallback.reason == reason && *fallback.source == *instance.source)
    {
        return;
    }

    ipp_core::diagnostic!(
        Warn,
        "canvas paint fallback output={output:?} entity={:?}: {}: {reason}",
        instance.target.entity,
        instance.source
    );
    fallbacks.insert(
        key,
        super::paint::CanvasPaintFallback {
            source: instance.source.to_string(),
            reason,
        },
    );
}

fn srgb(value: u8) -> f32 {
    let encoded = f32::from(value) / 255.0;
    if encoded <= 0.04045 {
        encoded / 12.92
    } else {
        ((encoded + 0.055) / 1.055).powf(2.4)
    }
}
