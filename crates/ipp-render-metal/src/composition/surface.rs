//! Traverse composed Surfaces, prepare reusable Canvas images and draw their projections.

use ipp_core::systems::geometry::GeometryPlane;
use ipp_core::{
    HostRuntime, OutputKind, OutputRef, PublishedWorldAttachment,
    systems::render::plot_presentation::RenderEntity,
};
use ipp_render_scene::surface_budget::{
    self, SurfaceBudgetView, SurfaceHistory, SurfaceRequest, TARGET_PIXELS, anchor_distance,
    image_policy,
};
use ipp_render_scene::{
    canvas::surface_layer_depth,
    canvas_images::{CanvasContent, image_projection},
    screen_damage::Repaint,
    statistics::SurfaceCachePresentation as Mode,
};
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
    canvas_images::{CachedCanvas, SurfaceActivity},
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
    canvas_image: Option<PreparedImage>,
    request: Option<SurfaceRequest<CanvasContent>>,
    interaction_eligible: bool,
    unavailable: bool,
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
        planes: &[GeometryPlane; 6],
        mut draw: Option<&mut DrawResources<'_>>,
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
            for surface in
                ipp_render_scene::camera::surfaces(host, &visit, planes, source.output, parent)
            {
                let (entity, output, edge) = (surface.entity, surface.output, surface.edge);
                if !surface.visible {
                    if let Some(draw) = draw.as_deref_mut()
                        && output.kind() == OutputKind::Canvas
                        && ipp_render_scene::canvas::tracks_surface_cache(host, edge)
                    {
                        let state = self
                            .surface_activity
                            .get_mut(&entity)
                            .filter(|state| state.output == output && state.token == edge.token);
                        let (band, history) = state.map_or_else(Default::default, |state| {
                            // The attachment is still live. Visibility alone must not
                            // advance its animation or settle counters.
                            state.frame = self.frame_number;
                            (state.band, state.history)
                        });
                        draw.observe_surface(entity, Mode::Culled, band, None, history);
                    }
                    continue;
                }

                visits.push(SurfaceVisit {
                    entity,
                    edge,
                    child: OutputSource {
                        output,
                        publication: surface.publication,
                    },
                    model: surface.model,
                    analytic: None,
                    column_start: None,
                    paint_image: None,
                    canvas_image: None,
                    request: None,
                    interaction_eligible: surface.interaction_eligible,
                    unavailable: false,
                });
            }
        }
        Ok(visits)
    }

    pub(super) fn plan_surface_budget(
        &self,
        host: &HostRuntime,
        visits: &mut [SurfaceVisit<'_>],
        view: SurfaceBudgetView,
        draw: &DrawResources<'_>,
    ) {
        for visit in visits.iter_mut() {
            let history = self
                .surface_activity
                .get(&visit.entity)
                .filter(|state| {
                    state.output == visit.child.output && state.token == visit.edge.token
                })
                .map_or_else(SurfaceHistory::default, |state| SurfaceHistory {
                    band: Some(state.band),
                    paint: Some(state.seen_paint),
                    refresh: state.refresh,
                });
            visit.request = view.request(
                host,
                visit.edge,
                visit.model,
                visit.interaction_eligible,
                history,
                CanvasContent::leaf::<crate::device::Object>,
            );
        }
        surface_budget::admit(
            visits,
            |visit| visit.request.as_mut(),
            draw.target_pixels,
            self.surface_budget
                .saturating_sub((draw.cached_pixels * 4) as usize),
        );
    }

    pub(super) fn prepare_canvas_image(
        &mut self,
        host: &HostRuntime,
        visit: &mut SurfaceVisit<'_>,
        view: SurfaceView<'_>,
        draw: &mut DrawResources<'_>,
    ) -> Result<(), MetalRenderError> {
        let SurfaceView {
            projection: view,
            camera,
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
        #[cfg(feature = "instrumentation")]
        let _cache_trace =
            ipp_core::profiling::CpuTraceScope::new("MetalRenderService.surface-cache");
        let layer_depth = surface_layer_depth(host, visit.edge);
        let layered = layer_depth != 0.0;
        let policy = visit.edge.surface_cache_policy;
        let current_image = !affine && (layered || policy.is_some());
        if !current_image && policy.is_none() {
            return Ok(());
        }
        let policy = image_policy(visit.edge);

        let distance = anchor_distance(visit.model, camera);
        let paint = scene.canvas.paint_revision;
        let new = || SurfaceActivity {
            output: visit.child.output,
            token: visit.edge.token.clone(),
            band: policy.initial_band(distance),
            frame: self.frame_number,
            seen_paint: paint,
            refresh: Default::default(),
            history: Default::default(),
            cached: None,
        };
        let state = self
            .surface_activity
            .entry(visit.entity)
            .or_insert_with(new);
        if state.output != visit.child.output || state.token != visit.edge.token {
            *state = new();
        }
        state.frame = self.frame_number;
        state.band = policy.band(distance, state.band);
        let band = state.band;
        let paint_changed = std::mem::replace(&mut state.seen_paint, paint) != paint;
        let interaction = scene.canvas.interaction.requires_direct() && visit.interaction_eligible;
        let mut direct = |draw: &mut DrawResources<'_>, state: &mut SurfaceActivity, mode| {
            if mode != Mode::Animated {
                state.refresh = Default::default();
            }
            visit.unavailable = !affine;
            if affine {
                let work = &mut draw.frame.statistics;
                work.surface_cache_direct += 1;
                work.surface_cache_fallbacks += u32::from(mode == Mode::Fallback);
                work.surface_cache_animated += u32::from(mode == Mode::Animated);
            }
            draw.observe_surface(
                visit.entity,
                if affine {
                    mode
                } else {
                    Mode::Unavailable
                },
                band,
                None,
                state.history,
            );
        };

        if affine && (layered || interaction || band == 0) {
            direct(
                draw,
                state,
                if layered {
                    Mode::Layered
                } else if interaction {
                    Mode::Interaction
                } else {
                    Mode::Near
                },
            );
            return Ok(());
        }

        if affine
            && state
                .refresh
                .direct_while_animated(policy.force_cache, paint_changed)
        {
            direct(draw, state, Mode::Animated);
            return Ok(());
        }

        let Some(request) = &visit.request else {
            direct(draw, state, Mode::Unavailable);
            return Ok(());
        };
        let (size, pixels, content) = (request.size, request.pixels, request.content);
        if !request.admitted || draw.target_pixels + pixels > TARGET_PIXELS {
            direct(draw, state, Mode::Fallback);
            return Ok(());
        }

        let prior = state.cached.take();
        let reusable = prior
            .as_ref()
            .filter(|cached| cached.target.size() == size && cached.target.layered() == layered);
        let unchanged =
            content.is_some() && reusable.is_some_and(|cached| cached.content == content);
        let may_defer = band != 0
            && !layered
            && reusable.is_some_and(|cached| {
                draw.time >= cached.time
                    && cached
                        .content
                        .zip(content)
                        .is_some_and(|(previous, next)| previous.same_resources(&next))
            });
        let throttled = may_defer
            && reusable.is_some_and(|cached| {
                draw.time - cached.time + 1e-9 < policy.refresh_interval_at(band)
            });
        let changed_and_due = may_defer && !unchanged && paint_changed && !throttled;
        if affine
            && state
                .refresh
                .capped_repaint(policy.force_cache, changed_and_due)
        {
            direct(draw, state, Mode::Animated);
            return Ok(());
        }

        let target = reusable
            .map(|cached| cached.target.clone())
            .or_else(|| self.device.target(size, layered).map(Rc::new));
        let Some(target) = target else {
            direct(draw, state, Mode::Fallback);
            return Ok(());
        };
        let mut history = state.history;
        if reusable.is_none() {
            draw.frame.statistics.surface_cache_allocations += 1;
        }
        draw.target_pixels += pixels;
        if affine {
            draw.cached_pixels += pixels;
        }

        let mode;
        let (publication, content, time, included, damage) =
            if let Some(cached) = reusable.filter(|_| unchanged || throttled) {
                mode = Mode::Reused;
                history.reused(&mut draw.frame.statistics);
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
                let first = self.paths.borrow().first_glyph_draws();
                let previous_damage = reusable.and_then(|image| image.damage.as_ref());
                let damage = (content.is_some() && !layered)
                    .then(|| CanvasDamage::capture(host, scene, size, previous_damage));
                let region = damage
                    .as_ref()
                    .and_then(|next| next.region(previous_damage).map(|region| (next, region)));
                #[cfg(feature = "instrumentation")]
                let _damage_trace = region
                    .map(|_| ipp_core::profiling::CpuTraceScope::new("MetalCanvasDamage.repaint"));
                #[cfg(feature = "instrumentation")]
                draw.frame.gpu_scope(
                    crate::MetalGpuScope::CacheRepaint,
                    visit.entity.world,
                    Some(visit.entity.entity),
                );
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
                let projection = image_projection(geometry, extent, view, visit.model);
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
                    let state = self.surface_activity.get_mut(&visit.entity).unwrap();
                    direct(draw, state, Mode::Fallback);
                    return Ok(());
                }

                mode = Mode::Repainted;
                history.repainted(
                    &mut draw.frame.statistics,
                    draw.time,
                    size,
                    region.map(|(_, rect)| rect),
                );
                let stable = first == self.paths.borrow().first_glyph_draws();
                (
                    visit.child.publication,
                    if stable {
                        content
                    } else {
                        None
                    },
                    draw.time,
                    included,
                    if stable {
                        damage
                    } else {
                        None
                    },
                )
            };
        draw.observe_surface(visit.entity, mode, band, Some(&target), history);
        let state = self.surface_activity.get_mut(&visit.entity).unwrap();
        state.history = history;
        state.cached = Some(CachedCanvas {
            target: target.clone(),
            content,
            damage,
            publication,
            frame: self.frame_number,
            time,
        });
        visit.canvas_image = Some(PreparedImage {
            target,
            included,
        });
        Ok(())
    }

    pub(super) fn draw_surface(
        &self,
        host: &HostRuntime,
        visit: &mut SurfaceVisit<'_>,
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
        if visit.unavailable {
            draw.summary.fail();
            return Ok(());
        }
        let image = match visit.child.output.kind() {
            OutputKind::Camera => draw.images.get(&key),
            OutputKind::Canvas => visit.canvas_image.as_ref(),
        };
        if let Some(image) = image {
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
                if let Some(mut analytic) = visit.analytic.take() {
                    analytic.set_scale(scale);
                    if let Some(image) = visit.paint_image.take() {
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
