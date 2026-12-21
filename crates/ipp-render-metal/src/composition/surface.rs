//! Traverse composed Surfaces, prepare reusable Canvas images and draw their projections.

use ipp_core::{
    HostRuntime, OutputKind, OutputRef, PublishedWorldAttachment, WorldAttachmentMode,
    systems::{render::plot_presentation::RenderEntity, surface::SurfaceCachePolicy},
};
use ipp_render_scene::screen_damage::Repaint;
use std::{collections::BTreeMap, rc::Rc};

use super::{
    DrawResources, MetalRenderError, MetalRenderService, OutputSource, PreparedImage, SurfaceView,
};
use crate::{
    analytic_surface::AnalyticSurface,
    canvas::{
        CanvasPass, CanvasPlacement, CanvasProjection, CanvasScene, image_layer_order,
        surface_projection,
    },
    canvas_damage::CanvasDamage,
    canvas_images::{self, CachedCanvas, CanvasContent},
    device::{CanvasBinding, Frame, Target},
    lighting::{LightCatalog, LightSelections, Lighting, light_receiver},
};

pub(super) struct SurfaceVisit<'a> {
    pub(super) entity: RenderEntity,
    pub(super) edge: &'a PublishedWorldAttachment,
    pub(super) child: OutputSource,
    pub(super) model: [f32; 16],
    pub(super) analytic: Option<AnalyticSurface<'a>>,
    pub(super) column_start: Option<u32>,
    pub(super) paint_image: Option<Rc<Target>>,
}

// Bound transient column storage to 2 MiB per camera. Groups beyond the
// budget continue to use the analytic fragment intersection.
pub(super) fn prepare_canvas_columns(
    surfaces: &mut [SurfaceVisit<'_>],
    view: [f32; 16],
    viewport: [u32; 2],
    frame: &mut Frame,
) {
    let stride = viewport[0] + 2;
    let capacity = 16.min(32_768 / stride as usize);
    let mut mappings = Vec::new();

    for visit in surfaces.iter_mut() {
        if visit.child.output.kind() != OutputKind::Canvas
            || visit.edge.layer_spacing != 0.0
            || visit.edge.surface_cache_policy.is_some()
        {
            continue;
        }
        let Some(geometry) = &visit.edge.surface_geometry else {
            continue;
        };
        if let Some(analytic) =
            AnalyticSurface::prepare(geometry, view, visit.model, [1.0; 2], viewport)
        {
            if mappings.len() < capacity
                && let Some(mapping) = analytic.column_mapping()
            {
                visit.column_start = Some(mappings.len() as u32 * stride);
                mappings.push(mapping);
            }
            visit.analytic = Some(analytic);
        }
    }

    if mappings.is_empty() {
        return;
    }

    #[cfg(feature = "instrumentation")]
    let _trace =
        ipp_core::profiling::CpuTraceScope::new("MetalRenderService.prepare_canvas_columns");
    if !frame.canvas_columns(&mappings, viewport) {
        for visit in surfaces {
            visit.column_start = None;
        }
    }
}

pub(super) fn surface_depth(view: [f32; 16], model: [f32; 16]) -> f32 {
    view[14] + (0..3).map(|i| view[4 * i + 2] * model[12 + i]).sum::<f32>()
}

pub(super) fn surface_lights(
    lights: &LightCatalog,
    output: OutputRef,
    surface: &SurfaceVisit<'_>,
    history: &mut LightSelections,
) -> Lighting {
    let bounds = surface.edge.surface_geometry.as_ref().and_then(|geometry| {
        match geometry.bounds([0.0; 2]).ok()? {
            ipp_core::systems::geometry::GeometryShape::Box {
                min,
                max,
            } => Some((min.map(|value| value as f32), max.map(|value| value as f32))),
            _ => None,
        }
    });
    let (center, radius) = light_receiver(surface.model, bounds);
    lights.select(output, surface.entity, center, radius, history)
}

impl MetalRenderService {
    pub(super) fn surfaces<'a>(
        &mut self,
        host: &'a HostRuntime,
        source: OutputSource,
    ) -> Result<Vec<SurfaceVisit<'a>>, MetalRenderError> {
        self.traversal
            .reset(host, source.publication, Some(source.output))
            .map_err(|_| MetalRenderError::InvalidCamera)?;
        let mut visits = Vec::new();
        while let Some(visit) = self.traversal.next(host) {
            let parent = visit
                .placement
                .render_matrix()
                .map_err(|_| MetalRenderError::InvalidCamera)?;
            for edge in &visit.publication.attachments {
                if edge.mode == WorldAttachmentMode::Spatial
                    || edge
                        .placement_output
                        .is_some_and(|owner| owner != source.output)
                {
                    continue;
                }
                if let Some((output, publication)) =
                    edge.output.zip(host.attached_publication(edge))
                {
                    let local = edge.placement.map(|v| v as f32);
                    let model = ipp_core::math::multiply(parent, local);
                    visits.push(SurfaceVisit {
                        entity: RenderEntity {
                            world: visit.publication.world,
                            entity: edge.anchor,
                            incarnation: edge.surface_incarnation.unwrap_or(0),
                        },
                        edge,
                        child: OutputSource {
                            output,
                            publication: publication.id,
                        },
                        model,
                        analytic: None,
                        column_start: None,
                        paint_image: None,
                    });
                }
            }
        }
        Ok(visits)
    }

    pub(super) fn prepare_canvas_image(
        &mut self,
        host: &HostRuntime,
        visit: &SurfaceVisit<'_>,
        view: SurfaceView<'_>,
        draw: &mut DrawResources<'_>,
    ) -> Result<(), MetalRenderError> {
        let SurfaceView {
            projection: view,
            camera,
            viewport,
            lighting,
        } = view;
        if visit.child.output.kind() != OutputKind::Canvas {
            return Ok(());
        }
        let Some(geometry) = &visit.edge.surface_geometry else {
            return Ok(());
        };
        let scene = CanvasScene::new(host, visit.child.output, visit.child.publication)
            .ok_or(MetalRenderError::InvalidCanvas)?;
        let affine = geometry.exact_affine(0.0).is_some();
        let layered = visit.edge.layer_spacing != 0.0 && scene.canvas.layers.len() > 1;
        let policy = visit.edge.surface_cache_policy;
        let current_image = !affine && (layered || policy.is_some());
        if !current_image && policy.is_none() {
            return Ok(());
        }
        let content = CanvasContent::leaf(host, scene);
        let automatic = SurfaceCachePolicy {
            direct_distance: 100_000.0,
            resolution_scale: 1.0,
            allocation_priority: 1.0,
            max_refresh_hz: 240.0,
            max_texture_size: 0,
            force_cache: false,
        };
        let policy = policy.unwrap_or(automatic);
        let physical = geometry.physical_extent();
        let key = DrawResources::image_key(visit.child.output, physical);
        if draw.images.contains_key(&key) {
            return Ok(());
        }

        let distance = (visit.model[12] - camera[12])
            .hypot(visit.model[13] - camera[13])
            .hypot(visit.model[14] - camera[14]);
        let cached = self.cached_canvases.get(&visit.child.output);
        let band = cached.map_or_else(
            || policy.initial_band(distance),
            |cached| policy.band(distance, cached.band),
        );
        if (affine && band == 0) || (affine && content.is_none() && !layered) {
            return Ok(());
        }

        let matrix = ipp_core::math::multiply(view, visit.model);
        let Some(size) = canvas_images::projected_size(geometry, matrix, viewport, policy) else {
            return Ok(());
        };
        let pixels = u64::from(size[0])
            * u64::from(size[1])
            * if layered {
                2
            } else {
                1
            };
        if draw.target_pixels + pixels > 16 * 1024 * 1024 {
            return Ok(());
        }

        let reusable = cached
            .filter(|cached| cached.target.size() == size && cached.target.layered() == layered);
        let target = reusable
            .map(|cached| cached.target.clone())
            .or_else(|| self.device.target(size, layered).map(Rc::new));
        let Some(target) = target else {
            return Ok(());
        };

        let unchanged =
            content.is_some() && reusable.is_some_and(|cached| cached.content == content);
        let throttled = reusable.is_some_and(|cached| {
            content.is_some()
                && !layered
                && draw.time >= cached.time
                && draw.time - cached.time < policy.refresh_interval_at(band)
        });
        draw.target_pixels += pixels;

        let (publication, content, time, included, damage) =
            if let Some(cached) = reusable.filter(|_| unchanged || throttled) {
                let publication = if unchanged {
                    visit.child.publication
                } else {
                    cached.publication
                };
                (
                    publication,
                    cached.content,
                    cached.time,
                    BTreeMap::from([(visit.child.output, publication)]),
                    cached.damage.clone(),
                )
            } else {
                let failures = draw.summary.failed_draw_calls;
                let previous_damage = reusable.and_then(|image| image.damage.as_ref());
                let damage = (content.is_some() && !layered)
                    .then(|| CanvasDamage::capture(host, scene, size, previous_damage));
                let region = damage
                    .as_ref()
                    .and_then(|next| next.region(previous_damage).map(|region| (next, region)));
                #[cfg(feature = "instrumentation")]
                let _damage_trace = region
                    .map(|_| ipp_core::profiling::CpuTraceScope::new("MetalCanvasDamage.repaint"));
                let prepared = if let Some((_, region)) = region {
                    draw.frame.repaint_canvas(&target, lighting, region)
                } else {
                    draw.frame
                        .pass(Some(&target), [0.0; 4], Some(lighting), None)
                };
                if !prepared {
                    return Err(MetalRenderError::Device(
                        "could not encode cached Canvas pass".into(),
                    ));
                }
                let previous = std::mem::take(&mut draw.included);
                let extent = scene.canvas.logical_extent;
                let CanvasProjection::Plane {
                    matrix: image_matrix,
                    ..
                } = CanvasProjection::viewport(extent)
                else {
                    unreachable!()
                };
                let scale = std::array::from_fn(|i| physical[i] / f64::from(extent[i]));
                let scene_projection = surface_projection(view, visit.model, geometry, scale, 0.0);
                let projection = match scene_projection {
                    CanvasProjection::Plane {
                        world,
                        ..
                    } => CanvasProjection::Plane {
                        matrix: image_matrix,
                        world,
                    },
                    CanvasProjection::Surface {
                        matrix,
                        world,
                        geometry,
                        scale,
                        offset,
                        ..
                    } => CanvasProjection::Surface {
                        matrix,
                        world,
                        geometry,
                        scale,
                        offset,
                        image_projection: Some(image_matrix),
                    },
                    CanvasProjection::Analytic(_) => unreachable!(),
                };
                let placement = CanvasPlacement::root(extent);
                if let Some((damage, region)) = region {
                    self.draw_canvas_primitives(
                        host,
                        scene,
                        &placement,
                        &projection,
                        draw,
                        damage.entries(region),
                    );
                    draw.included.insert(scene.canvas.selection, scene.world.id);
                } else {
                    self.draw_canvas(host, scene, &placement, &projection, None, draw, 0, None);
                }
                let included = std::mem::replace(&mut draw.included, previous);
                if failures != draw.summary.failed_draw_calls {
                    self.cached_canvases.remove(&visit.child.output);
                    return Ok(());
                }
                (
                    visit.child.publication,
                    content,
                    draw.time,
                    included,
                    damage,
                )
            };
        self.cached_canvases.insert(
            visit.child.output,
            CachedCanvas {
                target: target.clone(),
                content,
                damage,
                publication,
                frame: self.frame_number,
                time,
                band,
            },
        );
        draw.images.insert(
            key,
            PreparedImage {
                target,
                included,
            },
        );
        Ok(())
    }

    pub(super) fn draw_surface(
        &self,
        host: &HostRuntime,
        visit: SurfaceVisit<'_>,
        view_projection: [f32; 16],
        draw: &mut DrawResources<'_>,
        repaint: Option<&Repaint>,
    ) -> Result<(), MetalRenderError> {
        let Some(geometry) = &visit.edge.surface_geometry else {
            return Ok(());
        };
        let physical = geometry.physical_extent();
        let model = visit.model;
        let key = DrawResources::image_key(visit.child.output, physical);
        if let Some(image) = draw.images.get(&key) {
            let extent = physical.map(|v| v as f32);
            let placement = CanvasPlacement::root(extent);
            let before = draw.summary.draw_calls;
            if image.target.layered() {
                let scene = CanvasScene::new(host, visit.child.output, visit.child.publication)
                    .ok_or(MetalRenderError::InvalidCanvas)?;
                for (id, offset) in image_layer_order(
                    scene,
                    geometry,
                    view_projection,
                    model,
                    visit.edge.layer_spacing,
                ) {
                    let projection =
                        surface_projection(view_projection, model, geometry, [1.0; 2], offset);
                    let mut pass = CanvasPass {
                        plot: false,
                        frame: draw.frame,
                        summary: draw.summary,
                        projection: &projection,
                        owner: 0,
                    };
                    pass.draw_image(
                        &placement,
                        CanvasBinding::Layer {
                            target: &image.target,
                            id,
                        },
                        extent,
                    );
                }
            } else {
                let projection =
                    surface_projection(view_projection, model, geometry, [1.0; 2], 0.0);
                let mut pass = CanvasPass {
                    plot: false,
                    frame: draw.frame,
                    summary: draw.summary,
                    projection: &projection,
                    owner: 0,
                };
                pass.draw_image(&placement, CanvasBinding::Target(&image.target), extent);
            }
            if draw.summary.draw_calls > before {
                draw.included.extend(
                    image
                        .included
                        .iter()
                        .map(|(&output, &publication)| (output, publication)),
                );
            }
            return Ok(());
        }

        match visit.child.output.kind() {
            OutputKind::Canvas => {
                let scene = CanvasScene::new(host, visit.child.output, visit.child.publication)
                    .ok_or(MetalRenderError::InvalidCanvas)?;
                let extent = scene.canvas.logical_extent;
                let scale = std::array::from_fn(|i| physical[i] / f64::from(extent[i]));
                let placement = CanvasPlacement::root(extent);
                let spacing = f64::from(visit.edge.layer_spacing);
                let projection =
                    |offset| surface_projection(view_projection, model, geometry, scale, offset);
                if let Some(mut analytic) = visit.analytic {
                    analytic.set_scale(scale);
                    if let Some(image) = visit.paint_image {
                        let mut pass = CanvasPass {
                            plot: false,
                            frame: draw.frame,
                            summary: draw.summary,
                            projection: &CanvasProjection::Analytic(&analytic),
                            owner: 0,
                        };
                        pass.draw_image(&placement, CanvasBinding::Screen(&image), extent);
                        draw.included.insert(scene.canvas.selection, scene.world.id);
                        return Ok(());
                    }
                    let roots = if analytic.needs_near_root() {
                        &[false, true][..]
                    } else {
                        &[false][..]
                    };
                    for &near in roots {
                        analytic.select_root(near);
                        if let Some(start) = visit.column_start {
                            analytic.use_columns(start);
                        }
                        self.draw_canvas_region(
                            host,
                            scene,
                            &placement,
                            &CanvasProjection::Analytic(&analytic),
                            draw,
                            repaint,
                        );
                    }
                    return Ok(());
                }
                if spacing == 0.0 {
                    self.draw_canvas_region(
                        host,
                        scene,
                        &placement,
                        &projection(0.0),
                        draw,
                        repaint,
                    );
                } else {
                    for (layer, offset) in image_layer_order(
                        scene,
                        geometry,
                        view_projection,
                        model,
                        visit.edge.layer_spacing,
                    ) {
                        self.draw_canvas(
                            host,
                            scene,
                            &placement,
                            &projection(offset),
                            Some(layer),
                            draw,
                            0,
                            None,
                        );
                    }
                }
            }
            OutputKind::Camera => {}
        }
        Ok(())
    }
}
