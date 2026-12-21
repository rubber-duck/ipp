//! Visibility, lighting and ordered submission for one completed Camera output.

use ipp_core::{
    HostRuntime, OutputKind, WorldAttachmentMode, WorldViewport,
    systems::{
        camera::CameraPublication,
        geometry::{GeometryBounds, GeometryPublication, GeometrySystem, frustum_planes},
        plot::{PlotPlaneLayout, PlotPlanePlacement, PlotPublication, PlotSystem},
        render::{
            RenderPublication, RenderSystem,
            plot_presentation::{RenderEntity, ScenePlotPlane, plane_facing, view_placement},
        },
    },
};
use ipp_render_scene::screen_damage::CanvasSurfaceView;

use super::{
    BACKGROUND, DrawResources, IDENTITY, MetalRenderError, MetalRenderService, OutputSource,
    SurfaceView,
    mesh::{MeshBindings, mesh_draw, submit_generated},
    surface::{prepare_canvas_columns, surface_depth, surface_lights},
};
use crate::{
    assets::{MetalMesh, MetalTexture, asset},
    canvas::{
        CanvasAssets, CanvasPass, CanvasPlacement, CanvasProjection, CanvasScene, PaintSources,
    },
    custom_mesh::CustomDraw,
    device::{Blend, Material, Target},
    lighting::{LightCatalog, light_receiver},
    particles,
};

enum Blended {
    Mesh(usize),
    Sprite(usize),
    Surface,
}

impl MetalRenderService {
    pub(super) fn camera_pass(
        &mut self,
        host: &HostRuntime,
        source: OutputSource,
        extent: [f64; 2],
        target: Option<&Target>,
        draw: &mut DrawResources<'_>,
    ) -> Result<(), MetalRenderError> {
        let OutputSource {
            output,
            publication,
        } = source;
        let camera = host
            .output(publication, output)
            .and_then(|chunk| chunk.data::<CameraPublication>())
            .ok_or(MetalRenderError::InvalidCamera)?;
        let lights = LightCatalog::prepare(host, &mut self.traversal, output, publication, camera)?;
        let lighting = lights.root();
        let camera_pose = camera
            .pose
            .render_matrix()
            .map_err(|_| MetalRenderError::InvalidCamera)?;
        let camera = camera
            .prepare_for_extent(extent)
            .map_err(|_| MetalRenderError::InvalidCamera)?;
        let mut surfaces = self.surfaces(host, source)?;
        surfaces.sort_by(|a, b| {
            surface_depth(camera.view_projection, b.model)
                .total_cmp(&surface_depth(camera.view_projection, a.model))
                .then_with(|| a.entity.cmp(&b.entity))
        });
        let viewport = target.map_or(draw.viewport, Target::size);
        for surface in &surfaces {
            let selected =
                if lights.over_capacity() && surface.child.output.kind() == OutputKind::Canvas {
                    Some(surface_lights(
                        &lights,
                        output,
                        surface,
                        &mut self.light_selections,
                    ))
                } else {
                    None
                };
            self.prepare_canvas_image(
                host,
                surface,
                SurfaceView {
                    projection: camera.view_projection,
                    camera: camera_pose,
                    viewport,
                    lighting: selected.as_ref().unwrap_or(&lighting),
                },
                draw,
            )?;
        }
        let shadow = self.shadow_pass(host, source, &lights, draw)?;
        prepare_canvas_columns(&mut surfaces, camera.view_projection, viewport, draw.frame);
        let repaint = if target.is_none()
            && output == draw.root
            && !lights.over_capacity()
            && shadow.is_none()
            && let [visit] = surfaces.as_slice()
            && visit.edge.layer_spacing == 0.0
            && visit.edge.surface_cache_policy.is_none()
            && let Some(world) = host.publication(publication)
            && !world
                .attachments
                .iter()
                .any(|edge| edge.mode == WorldAttachmentMode::Spatial)
            && world
                .chunk(RenderSystem::ID)
                .and_then(|chunk| chunk.data::<RenderPublication>())
                .is_none_or(|scene| {
                    scene.items.is_empty()
                        && !scene
                            .debug
                            .iter()
                            .any(|item| scene.state.show_all_debug_geometries || item.is_rendered)
                })
            && world
                .chunk(PlotSystem::ID)
                .and_then(|chunk| chunk.data::<PlotPublication>())
                .is_none_or(|plot| plot.charts.is_empty())
            && let Some(geometry) = &visit.edge.surface_geometry
            && let Some(scene) = CanvasScene::new(host, visit.child.output, visit.child.publication)
        {
            draw.root_repaint(
                host,
                scene,
                Some(CanvasSurfaceView {
                    camera: output,
                    projection: camera.view_projection,
                    model: visit.model,
                    geometry: geometry.clone(),
                    lighting,
                }),
            )
        } else {
            None
        };

        if repaint.is_none()
            && !lights.over_capacity()
            && (target.is_some() || draw.next_damage.is_none() || output != draw.root)
        {
            for visit in &mut surfaces {
                let Some(analytic) = &mut visit.analytic else {
                    continue;
                };
                if analytic.needs_near_root() {
                    continue;
                }
                let Some(scene) =
                    CanvasScene::new(host, visit.child.output, visit.child.publication)
                else {
                    continue;
                };
                let geometry = visit.edge.surface_geometry.as_ref().unwrap();
                let extent = scene.canvas.logical_extent;
                let physical = geometry.physical_extent();
                analytic.set_scale(std::array::from_fn(|i| physical[i] / f64::from(extent[i])));
                if let Some(start) = visit.column_start {
                    analytic.use_columns(start);
                }
                let view = CanvasSurfaceView {
                    camera: output,
                    projection: camera.view_projection,
                    model: visit.model,
                    geometry: geometry.clone(),
                    lighting,
                };
                visit.paint_image = self
                    .prepare_projected_paint(
                        host,
                        scene,
                        &scene.canvas.entries,
                        Some(view),
                        viewport,
                        &CanvasProjection::Analytic(analytic),
                        draw,
                    )?
                    .map(|image| image.target);
            }
        }

        self.traversal
            .reset(host, publication, Some(output))
            .map_err(|_| MetalRenderError::InvalidCamera)?;

        if !draw.frame.render_pass(
            target,
            BACKGROUND,
            Some(&lighting),
            shadow.as_deref(),
            repaint.as_ref().map(|r| r.scissor),
        ) {
            return Err(MetalRenderError::Device(
                "could not encode Camera pass".into(),
            ));
        }

        let mut pending: Option<MeshBindings<'_>> = None;
        let sprite_view = particles::SpriteView::new(camera.view_projection, camera_pose);
        let mut sprites = Vec::new();
        let mut blended_meshes = Vec::new();
        let mut transparency = Vec::new();
        let frustum = frustum_planes(camera.view_projection);
        let mut plots = Vec::new();
        let mut debug = Vec::new();
        self.instances.clear();
        let state = host
            .publication(publication)
            .and_then(|source| source.chunk(RenderSystem::ID))
            .and_then(|chunk| chunk.data::<RenderPublication>())
            .map(|render| render.state)
            .unwrap_or_default();
        while let Some(visit) = self.traversal.next(host) {
            let placement = visit
                .placement
                .render_matrix()
                .map_err(|_| MetalRenderError::InvalidCamera)?;
            if let Some(plot) = visit
                .publication
                .chunk(PlotSystem::ID)
                .and_then(|chunk| chunk.data::<PlotPublication>())
            {
                plots.push((visit.publication, placement, plot));
            }
            let Some(scene) = visit
                .publication
                .chunk(RenderSystem::ID)
                .and_then(|chunk| chunk.data::<RenderPublication>())
            else {
                continue;
            };
            debug.extend(
                scene
                    .debug
                    .iter()
                    .filter(|item| state.show_all_debug_geometries || item.is_rendered)
                    .map(|item| (placement, item)),
            );
            let geometry = visit
                .publication
                .chunk(GeometrySystem::ID)
                .and_then(|chunk| chunk.data::<GeometryPublication>());
            let local_frustum = frustum.map(|plane| visit.placement.local_plane(&plane));
            for item in &scene.items {
                if item.item.particle.is_none()
                    && item
                        .custom
                        .as_ref()
                        .is_none_or(|material| material.conservative_bounds)
                    && let Some(geometry) = geometry
                    && let Ok(index) = geometry
                        .entities
                        .binary_search_by_key(&item.item.entity, |entry| entry.entity)
                    && let Some(shape) = &geometry.entities[index].culling
                    && !shape.intersects_frustum(&local_frustum)
                {
                    continue;
                }
                let entity = RenderEntity {
                    world: visit.publication.world,
                    entity: item.item.entity,
                    incarnation: item.incarnation,
                };
                if let Some(particle) = item.item.particle.filter(|particle| particle.sprite) {
                    let texture = if let Some(key) = item.item.texture {
                        let Some(image) =
                            asset::<MetalTexture>(host, visit.publication.id, key.asset)
                                .and_then(|t| t.texture.as_ref())
                        else {
                            draw.summary.fail();
                            continue;
                        };
                        Some(image)
                    } else {
                        None
                    };
                    let model = if placement == IDENTITY {
                        item.item.model
                    } else {
                        ipp_core::math::multiply(placement, item.item.model)
                    };
                    let depth = if particle.additive {
                        f32::INFINITY
                    } else {
                        ipp_core::math::multiply(camera.view_projection, model)[14]
                    };
                    transparency.push((
                        depth,
                        entity,
                        Some(particle.id),
                        Blended::Sprite(sprites.len()),
                    ));
                    sprites.push((
                        texture,
                        particle.additive,
                        sprite_view.instance(&item.item, particle, placement, model),
                    ));
                    continue;
                }
                let Some((mut bindings, mut material)) = mesh_draw(
                    host,
                    visit.publication.id,
                    camera.view_projection,
                    placement,
                    &item.item,
                    item.palette.as_deref(),
                ) else {
                    draw.summary.fail();
                    continue;
                };
                if let Some(custom) = &item.custom
                    && let Some(mesh) =
                        asset::<MetalMesh>(host, visit.publication.id, item.item.mesh.asset)
                    && let Some(custom) = CustomDraw::resolve(
                        host,
                        visit.publication.id,
                        custom,
                        mesh.metadata.attributes(),
                    )
                {
                    custom.configure(&mut material);
                    material.surface[3] = f32::from(item.item.normals);
                    bindings.blend = custom.blend;
                    bindings.custom = Some(custom);
                }
                if lights.over_capacity()
                    && (item.item.pbr.is_some()
                        || item
                            .custom
                            .as_ref()
                            .is_some_and(|material| material.receives_light))
                {
                    let model = material.world_from_mesh;
                    let bounds =
                        asset::<MetalMesh>(host, visit.publication.id, item.item.mesh.asset)
                            .map(|mesh| mesh.metadata.bounds());
                    let ([x, y, z], radius) = light_receiver(model, bounds);
                    let selected = lights.select(
                        output,
                        entity,
                        [x, y, z],
                        radius,
                        &mut self.light_selections,
                    );
                    bindings.selected_lights = Some(Box::new(selected));
                }
                if bindings.blend != Blend::Opaque {
                    transparency.push((
                        material.clip_from_mesh[14],
                        entity,
                        Some(0),
                        Blended::Mesh(blended_meshes.len()),
                    ));
                    blended_meshes.push((bindings, material));
                    continue;
                }
                if let Some(previous) = &pending
                    && (!previous.matches(&bindings)
                        || self.instances.len() == Material::MAX_INSTANCES)
                {
                    previous.submit(draw.frame, &self.instances, draw.summary, Some(&lighting));
                    self.instances.clear();
                }
                pending = Some(bindings);
                self.instances.push(material);
            }
        }
        if let Some(bindings) = pending {
            bindings.submit(draw.frame, &self.instances, draw.summary, Some(&lighting));
        }

        for (placement, item) in debug {
            let Some(mesh) = self
                .generated
                .debug(&self.device, &item.geometry, self.frame_number)
            else {
                draw.summary.fail();
                continue;
            };
            let model = ipp_core::math::multiply(placement, item.model);
            let [r, g, b] = item.color_override.unwrap_or(state.debug_geometry_color);
            submit_generated(
                draw,
                mesh,
                model,
                camera.view_projection,
                [r, g, b, 1.0],
                None,
            );
        }

        for (publication, placement, plots) in &plots {
            for chart in &plots.charts {
                for plot in &chart.meshes {
                    let source = &plot.geometry.meshes[plot.mesh_index];
                    let custom = source
                        .material
                        .as_ref()
                        .zip(plot.render.custom.as_ref())
                        .and_then(|(streams, material)| {
                            let attributes = u32::from(!streams.colors.is_empty())
                                | (u32::from(!streams.uvs.is_empty()) << 1)
                                | (u32::from(!streams.normals.is_empty()) << 2);
                            CustomDraw::resolve(host, publication.id, material, attributes)
                        });
                    let Some(mesh) = self.generated.plot(&self.device, plot, custom.is_some())
                    else {
                        draw.summary.fail();
                        continue;
                    };
                    let color = plot.geometry.meshes[plot.mesh_index].color;
                    let model = ipp_core::math::multiply(*placement, plot.render.item.model);
                    submit_generated(draw, mesh, model, camera.view_projection, color, custom);
                }
            }
        }

        if !plots.is_empty() {
            let mut planes = Vec::new();
            for (publication, placement, plots) in plots {
                for chart in &plots.charts {
                    let chart_model = ipp_core::math::multiply(placement, chart.model);
                    for plane in chart.planes.iter() {
                        let model = ipp_core::math::multiply(chart_model, plane.model);
                        let model =
                            view_placement::model(model, chart_model, camera_pose, plane.placement)
                                .and_then(|model| {
                                    plane_facing::model(model, plane.facing, camera_pose)
                                })
                                .map_err(|_| MetalRenderError::InvalidCamera)?;
                        let paint = match (plane.layout, plane.placement) {
                            (PlotPlaneLayout::Callout, _) => chart.callout_paint.as_ref(),
                            (
                                PlotPlaneLayout::None,
                                PlotPlanePlacement::Axis {
                                    ..
                                },
                            ) => chart.axis_paint.as_ref(),
                            _ => None,
                        };
                        planes.push(ScenePlotPlane {
                            entity: RenderEntity {
                                world: publication.world,
                                entity: chart.target.entity,
                                incarnation: chart.target.incarnation,
                            },
                            target: chart.target,
                            publication: publication.id,
                            model,
                            chart_model,
                            paint,
                            geometry: &chart.geometry,
                            plane,
                        });
                    }
                }
            }
            let frame = self
                .plot_layouts
                .entry(output)
                .or_default()
                .frame(
                    &planes,
                    camera_pose,
                    camera.view_projection,
                    WorldViewport {
                        width: viewport[0],
                        height: viewport[1],
                        device_pixel_ratio: 1.0,
                    },
                    draw.time,
                )
                .map_err(|_| MetalRenderError::InvalidCamera)?;
            for plane in frame.iter() {
                let model = plane.model;
                let projection = CanvasProjection::Plane {
                    matrix: ipp_core::math::multiply(camera.view_projection, model),
                    world: Some(model),
                };
                let sources = PaintSources::Plot {
                    publication: plane.publication,
                    paints: [plane.paint, None],
                };
                let placement = CanvasPlacement::rectangle(plane.plane.clip);
                let mut pass = CanvasPass {
                    plot: true,
                    frame: draw.frame,
                    summary: draw.summary,
                    projection: &projection,
                    owner: 0,
                };
                for primitive in plane.plane.primitives.iter() {
                    pass.primitive(
                        &sources,
                        &placement,
                        None,
                        primitive,
                        CanvasAssets {
                            host,
                            device: &self.device,
                            paths: &mut self.paths.borrow_mut(),
                            web_images: &self.web_images,
                        },
                    );
                }
            }
        }

        for visit in &surfaces {
            transparency.push((
                surface_depth(camera.view_projection, visit.model),
                visit.entity,
                None,
                Blended::Surface,
            ));
        }
        // A Surface precedes a mesh at identical depth and identity. Stable sorting
        // retains publication order for ties within either type of mesh instance.
        transparency.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| (a.1, a.2).cmp(&(b.1, b.2)))
        });
        let mut surfaces = surfaces.into_iter();
        let mut ordered = transparency.into_iter().map(|item| item.3).peekable();
        while let Some(item) = ordered.next() {
            match item {
                Blended::Surface => {
                    let visit = surfaces.next().expect("one ordered entry per Surface");
                    let selected = if lights.over_capacity()
                        && visit.child.output.kind() == OutputKind::Canvas
                    {
                        Some(surface_lights(
                            &lights,
                            output,
                            &visit,
                            &mut self.light_selections,
                        ))
                    } else {
                        None
                    };
                    if let Some(selected) = &selected {
                        draw.frame.lighting(selected);
                    }
                    self.draw_surface(host, visit, camera.view_projection, draw, repaint.as_ref())?;
                    if selected.is_some() {
                        draw.frame.lighting(&lighting);
                    }
                }
                Blended::Mesh(index) => {
                    let (bindings, material) = &blended_meshes[index];
                    self.instances.clear();
                    self.instances.push(*material);
                    while let Some(Blended::Mesh(next)) = ordered.peek() {
                        let (other, material) = &blended_meshes[*next];
                        if self.instances.len() >= Material::MAX_INSTANCES
                            || !bindings.matches(other)
                        {
                            break;
                        }
                        self.instances.push(*material);
                        ordered.next();
                    }
                    bindings.submit(draw.frame, &self.instances, draw.summary, Some(&lighting));
                }
                Blended::Sprite(index) => {
                    let (texture, additive, sprite) = sprites[index];
                    self.sprites.clear();
                    self.sprites.push(sprite);
                    while let Some(Blended::Sprite(next)) = ordered.peek() {
                        let (next_texture, next_additive, sprite) = sprites[*next];
                        if self.sprites.len() >= particles::MAX_BATCH
                            || next_additive != additive
                            || next_texture.map(std::ptr::from_ref)
                                != texture.map(std::ptr::from_ref)
                        {
                            break;
                        }
                        self.sprites.push(sprite);
                        ordered.next();
                    }
                    if draw
                        .frame
                        .sprites(&sprite_view, &self.sprites, texture, additive)
                    {
                        draw.summary.draw_calls += 1;
                        draw.summary.triangles += self.sprites.len() as u32 * 2;
                    } else {
                        draw.summary.fail();
                    }
                }
            }
        }
        draw.included.insert(output, publication);
        Ok(())
    }
}
