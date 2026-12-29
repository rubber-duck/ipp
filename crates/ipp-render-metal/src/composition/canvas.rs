//! Canvas paint preparation, retained draw runs and ordered attachment composition.

use ipp_core::{
    HostRuntime,
    systems::canvas::{CanvasPaintEntry, CanvasPrimitive},
};
use ipp_render_scene::screen_damage::{CanvasSurfaceView, Repaint};
use std::{rc::Rc, sync::Arc};

use super::{DrawResources, MetalRenderError, MetalRenderService, statistics::ImageHistory};
use crate::{
    canvas::{
        CanvasAssets, CanvasPass, CanvasPlacement, CanvasProjection, CanvasScene, PaintSources,
        PlacedChild,
    },
    canvas_batches::{Lookup, PRIMITIVES_PER_RUN, RunKey},
    canvas_images::{PaintImage, ProjectedPaint},
    device::CanvasBinding,
};

impl MetalRenderService {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_projected_paint(
        &mut self,
        host: &HostRuntime,
        scene: CanvasScene<'_>,
        entries: &[Arc<CanvasPaintEntry>],
        view: Option<CanvasSurfaceView>,
        size: [u32; 2],
        projection: &CanvasProjection<'_>,
        draw: &mut DrawResources<'_>,
    ) -> Result<Option<PaintImage>, MetalRenderError> {
        let Some(content) = ProjectedPaint::content(scene, entries) else {
            return Ok(None);
        };

        let extent = scene.canvas.logical_extent;
        let output = scene.canvas.selection;
        let key = (view.as_ref().map_or(output, |v| v.camera), output);
        // Optional paint images have a separate budget from required child Camera targets.
        let pixels = u64::from(size[0]) * u64::from(size[1]);
        if draw.paint_pixels + pixels > 8 * 1024 * 1024 {
            return Ok(None);
        }

        let stable = self
            .projected_paints
            .get(&key)
            .is_some_and(|p| p.size == size && p.view == view && p.content == content);
        if !stable {
            self.projected_paints.insert(
                key,
                ProjectedPaint {
                    content,
                    view,
                    size,
                    frame: self.frame_number,
                    image: None,
                },
            );
            return Ok(None);
        }

        draw.paint_pixels += pixels;
        let paint = self
            .projected_paints
            .get_mut(&key)
            .expect("matched paint inputs");
        paint.frame = self.frame_number;
        if let Some(image) = &mut paint.image {
            if view.is_some() {
                image.history.reused(&mut draw.frame.statistics);
            }
            return Ok(Some(image.clone()));
        }

        let Some(target) = self.device.target(size, false).map(Rc::new) else {
            return Ok(None);
        };
        if view.is_some() {
            draw.frame.statistics.surface_cache_allocations += 1;
        }
        #[cfg(feature = "instrumentation")]
        draw.frame
            .gpu_scope(crate::MetalGpuScope::CacheRepaint, output.world(), None);
        if !draw.frame.pass(
            Some(&target),
            [0.; 4],
            view.as_ref().map(|v| &v.lighting),
            None,
        ) {
            return Err(MetalRenderError::Device(
                "could not encode projected Canvas paint".into(),
            ));
        }
        let failures = draw.summary.failed_draw_calls;
        self.draw_canvas_primitives(
            host,
            scene,
            &CanvasPlacement::root(extent),
            projection,
            draw,
            entries.iter().map(AsRef::as_ref),
        );
        if draw.summary.failed_draw_calls != failures {
            return Ok(None);
        }

        let mut bounds = [extent[0], extent[1], 0., 0.];
        for entry in entries {
            let rect = ipp_render_scene::canvas_damage::paint_bounds(host, scene, entry);
            for i in 0..2 {
                let pad = extent[i] / size[i] as f32;
                bounds[i] = bounds[i].min(rect[i] - pad).max(0.);
                bounds[i + 2] = bounds[i + 2].max(rect[i + 2] + pad).min(extent[i]);
            }
        }
        let mut history = ImageHistory::default();
        if view.is_some() {
            history.repainted(&mut draw.frame.statistics, draw.time, size, None);
        }
        let image = PaintImage {
            history,
            target,
            bounds,
        };
        self.projected_paints.get_mut(&key).unwrap().image = Some(image.clone());
        Ok(Some(image))
    }

    pub(super) fn draw_canvas_region(
        &self,
        host: &HostRuntime,
        scene: CanvasScene<'_>,
        placement: &CanvasPlacement,
        projection: &CanvasProjection<'_>,
        draw: &mut DrawResources<'_>,
        repaint: Option<&Repaint>,
    ) {
        if let Some(repaint) = repaint {
            #[cfg(feature = "instrumentation")]
            let _trace = ipp_core::profiling::CpuTraceScope::new("MetalCanvasDamage.root_repaint");
            self.draw_canvas_primitives(
                host,
                scene,
                placement,
                projection,
                draw,
                repaint
                    .indices
                    .iter()
                    .map(|&i| scene.canvas.entries[i].as_ref()),
            );
            draw.included.insert(scene.canvas.selection, scene.world.id);
        } else if let Some(direct) = draw.next_damage.as_ref().filter(|d| d.recordable)
            && matches!(projection, CanvasProjection::Plane { .. })
        {
            if let Some(recording) = &direct.prepared {
                self.paths.borrow_mut().replay_glyphs();
                recording.replay(draw.frame, draw.summary);
            } else {
                let before = (draw.summary.draw_calls, draw.summary.triangles);
                let record = direct.repeated && draw.frame.begin_canvas_record();
                self.draw_canvas_primitives(
                    host,
                    scene,
                    placement,
                    projection,
                    draw,
                    scene.canvas.entries.iter().map(AsRef::as_ref),
                );
                if record {
                    draw.next_damage.as_mut().expect("direct Canvas").prepared =
                        self.canvas_batches.borrow().finish_root(
                            draw.frame,
                            draw.summary.draw_calls - before.0,
                            draw.summary.triangles - before.1,
                        );
                }
            }
            draw.included.insert(scene.canvas.selection, scene.world.id);
        } else {
            self.draw_canvas(host, scene, placement, projection, None, draw, 0, None);
        }
    }

    fn draw_retained_canvas(
        &self,
        host: &HostRuntime,
        scene: CanvasScene<'_>,
        placement: &CanvasPlacement,
        projection: &CanvasProjection<'_>,
        draw: &mut DrawResources<'_>,
    ) -> bool {
        let entries = &scene.canvas.entries;
        if entries.len() < 8
            || entries.iter().any(|entry| {
                !matches!(entry.as_ref(), CanvasPaintEntry::Primitive { primitive, .. }
                if !matches!(primitive, CanvasPrimitive::Html { .. }))
            })
        {
            return false;
        }

        let Some(key) = draw
            .frame
            .presentation_extent()
            .and_then(|size| RunKey::new(projection, size, scene.canvas))
        else {
            return false;
        };

        let mut batches = self.canvas_batches.borrow_mut();
        for (index, run) in entries.chunks(PRIMITIVES_PER_RUN).enumerate() {
            let start = index * PRIMITIVES_PER_RUN;
            let lookup = batches.lookup(
                scene.canvas,
                key,
                start..start + run.len(),
                draw.frame,
                draw.summary,
            );
            if matches!(lookup, Lookup::Replayed) {
                continue;
            }

            let before = (
                draw.summary.draw_calls,
                draw.summary.triangles,
                draw.summary.failed_draw_calls,
            );
            self.draw_canvas_primitives(
                host,
                scene,
                placement,
                projection,
                draw,
                run.iter().map(AsRef::as_ref),
            );
            if let Lookup::Record(id) = lookup {
                let counts = (before.2 == draw.summary.failed_draw_calls).then(|| {
                    (
                        draw.summary.draw_calls - before.0,
                        draw.summary.triangles - before.1,
                    )
                });
                batches.finish(id, draw.frame, counts);
            }
        }

        true
    }

    pub(super) fn draw_canvas_primitives<'a>(
        &self,
        host: &HostRuntime,
        scene: CanvasScene<'_>,
        placement: &CanvasPlacement,
        projection: &CanvasProjection<'_>,
        draw: &mut DrawResources<'_>,
        entries: impl Iterator<Item = &'a CanvasPaintEntry>,
    ) {
        #[cfg(feature = "instrumentation")]
        let _canvas_allocations = ipp_core::profiling::AllocationScope::render_canvas();

        let mut paths = self.paths.borrow_mut();
        for entry in entries {
            let CanvasPaintEntry::Primitive {
                space,
                primitive,
                ..
            } = entry
            else {
                unreachable!("only leaf Canvas entries use this path");
            };
            let mut pass = CanvasPass {
                plot: false,
                frame: draw.frame,
                summary: draw.summary,
                projection,
                owner: entry.layer().saturating_add(1),
            };
            pass.primitive(
                &PaintSources::Canvas(scene),
                placement,
                space.as_deref(),
                primitive,
                CanvasAssets {
                    host,
                    device: &self.device,
                    paths: &mut paths,
                    web_images: &self.web_images,
                },
            );
        }
    }

    #[allow(clippy::too_many_arguments, clippy::only_used_in_recursion)]
    pub(super) fn draw_canvas(
        &self,
        host: &HostRuntime,
        scene: CanvasScene<'_>,
        placement: &CanvasPlacement,
        projection: &CanvasProjection<'_>,
        layer: Option<u32>,
        draw: &mut DrawResources<'_>,
        depth: u32,
        inherited_owner: Option<u32>,
    ) {
        #[cfg(feature = "instrumentation")]
        let _canvas_allocations = ipp_core::profiling::AllocationScope::render_canvas();

        if depth >= 64 {
            draw.summary.fail();
            return;
        }
        if depth == 0
            && layer.is_none()
            && inherited_owner.is_none()
            && self.draw_retained_canvas(host, scene, placement, projection, draw)
        {
            draw.included.insert(scene.canvas.selection, scene.world.id);
            return;
        }

        let overlay = if depth == 0 && draw.root == scene.canvas.selection {
            draw.overlay.take()
        } else {
            None
        };
        let entries = if overlay.is_some() {
            &scene.canvas.entries[..1]
        } else {
            &scene.canvas.entries
        };
        for entry in entries {
            if layer.is_some_and(|layer| entry.layer() != layer) {
                continue;
            }
            let owner = inherited_owner.unwrap_or_else(|| entry.layer());
            let owner_id = owner.saturating_add(1);
            match entry.as_ref() {
                CanvasPaintEntry::Primitive {
                    space,
                    primitive,
                    ..
                } => {
                    let mut pass = CanvasPass {
                        plot: false,
                        frame: draw.frame,
                        summary: draw.summary,
                        projection,
                        owner: owner_id,
                    };
                    pass.primitive(
                        &PaintSources::Canvas(scene),
                        placement,
                        space.as_deref(),
                        primitive,
                        CanvasAssets {
                            host,
                            device: &self.device,
                            paths: &mut self.paths.borrow_mut(),
                            web_images: &self.web_images,
                        },
                    );
                }
                CanvasPaintEntry::Attachment(slot) => {
                    let Ok(Some(child)) = scene.placed_child(host, placement, slot) else {
                        continue;
                    };
                    match child {
                        PlacedChild::Canvas(child, placed) => self.draw_canvas(
                            host,
                            child,
                            &placed,
                            projection,
                            None,
                            draw,
                            depth + 1,
                            Some(owner),
                        ),
                        PlacedChild::Camera(output, _, placed) => {
                            let key = DrawResources::image_key(output, slot.physical_extent);
                            let Some(image) = draw.images.get(&key) else {
                                continue;
                            };
                            let before = draw.summary.draw_calls;
                            CanvasPass {
                                plot: false,
                                frame: draw.frame,
                                summary: draw.summary,
                                projection,
                                owner: owner_id,
                            }
                            .draw_image(
                                &placed,
                                CanvasBinding::Target(&image.target),
                                slot.physical_extent.map(|v| v as f32),
                            );
                            if draw.summary.draw_calls > before {
                                draw.included.extend(
                                    image
                                        .included
                                        .iter()
                                        .map(|(&output, &publication)| (output, publication)),
                                );
                            }
                        }
                    }
                }
            }
        }
        if let Some(image) = overlay {
            CanvasPass {
                plot: false,
                frame: draw.frame,
                summary: draw.summary,
                projection,
                owner: 0,
            }
            .draw_image(
                &CanvasPlacement::rectangle(image.bounds),
                CanvasBinding::Target(&image.target),
                scene.canvas.logical_extent,
            );
        }
        draw.included.insert(scene.canvas.selection, scene.world.id);
    }
}
