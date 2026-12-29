//! Visibility, lighting and ordered submission for one completed Camera output.

use ipp_core::{
    HostRuntime, OutputKind, WorldAttachmentMode, WorldViewport,
    systems::{
        camera::CameraPublication,
        geometry::frustum_planes,
        plot::{PlotPublication, PlotSystem},
        render::{RenderPublication, RenderSystem, plot_presentation::RenderEntity},
    },
};
use ipp_render_scene::{
    camera::{items, plot_material, plot_planes},
    screen_damage::CanvasSurfaceView,
    transparency::{Blended, Transparency},
};

use super::{
    BACKGROUND, DrawResources, IDENTITY, MetalRenderError, MetalRenderService, OutputSource,
    SurfaceView,
    mesh::{MeshBindings, mesh_draw, submit_generated},
    surface::{prepare_canvas_columns, surface_lights},
};
use crate::{
    assets::MetalTexture,
    canvas::{
        CanvasAssets, CanvasPass, CanvasPlacement, CanvasProjection, CanvasScene, PaintSources,
    },
    custom_mesh::CustomDraw,
    device::{Blend, Material, Target},
    lighting::{LightCatalog, light_receiver},
    particles,
};

impl MetalRenderService {
    fn submit_plot(
        &mut self,
        draw: &mut DrawResources<'_>,
        plot: &ipp_core::systems::plot::PlotPublishedMesh,
        model: [f32; 16],
        view: [f32; 16],
        custom: Option<CustomDraw<'_>>,
        blended: bool,
    ) {
        let clip_from_mesh = ipp_core::math::multiply(view, model);
        let Some(mesh) = self.generated.plot(
            &self.device,
            plot,
            custom.is_some(),
            blended.then_some(clip_from_mesh),
        ) else {
            draw.summary.fail();
            return;
        };
        submit_generated(
            draw,
            mesh,
            model,
            clip_from_mesh,
            plot.geometry.meshes[plot.mesh_index].color,
            custom,
        );
    }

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
        #[cfg(feature = "instrumentation")]
        let stage = ipp_core::profiling::CpuTraceScope::new("MetalRenderService.lighting");
        let lights = LightCatalog::prepare(host, &mut self.traversal, output, publication, camera)?;
        #[cfg(feature = "instrumentation")]
        drop(stage);

        let lighting = lights.root();
        #[cfg(feature = "instrumentation")]
        let stage = ipp_core::profiling::CpuTraceScope::new("MetalRenderService.scene");
        let camera_pose = camera
            .pose
            .render_matrix()
            .map_err(|_| MetalRenderError::InvalidCamera)?;
        let camera = camera
            .prepare_for_extent(extent)
            .map_err(|_| MetalRenderError::InvalidCamera)?;
        let frustum = frustum_planes(camera.view_projection);
        let mut surfaces = self.surfaces(host, source, &frustum, Some(draw))?;
        #[cfg(feature = "instrumentation")]
        drop(stage);

        let viewport = target.map_or(draw.viewport, Target::size);
        self.plan_surface_budget(
            host,
            &mut surfaces,
            ipp_render_scene::surface_budget::SurfaceBudgetView {
                projection: camera.view_projection,
                camera: camera_pose,
                viewport,
            },
            draw,
        );
        for surface in &mut surfaces {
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

        #[cfg(feature = "instrumentation")]
        draw.frame
            .gpu_scope(crate::MetalGpuScope::Camera, output.world(), None);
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
        let mut transparency = Transparency::new(camera.view_projection);
        let mut blended_plots = Vec::new();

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
            for (item, entity, culled) in items(&visit, scene, frustum) {
                if culled {
                    continue;
                }
                if let Some(particle) = item.item.particle.filter(|particle| particle.sprite) {
                    let texture = if let Some(key) = item.item.texture {
                        let Some(image) =
                            MetalTexture::allocation(host, visit.publication.id, key.asset)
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
                    transparency.push(
                        model,
                        entity,
                        Some(particle),
                        Blended::Sprite(sprites.len()),
                    );
                    sprites.push((
                        texture,
                        particle.additive,
                        sprite_view.instance(&item.item, particle, placement, model),
                    ));
                    continue;
                }
                let Some((mut bindings, mut material, metadata)) = mesh_draw(
                    host,
                    visit.publication.id,
                    camera.view_projection,
                    placement,
                    item,
                ) else {
                    draw.summary.fail();
                    continue;
                };
                if let Some(custom) = &bindings.custom {
                    custom.configure(&mut material);
                    material.surface[3] = f32::from(item.item.normals);
                }
                if lights.over_capacity()
                    && (item.item.pbr.is_some()
                        || item
                            .custom
                            .as_ref()
                            .is_some_and(|material| material.receives_light))
                {
                    let model = material.world_from_mesh;
                    let ([x, y, z], radius) = light_receiver(model, Some(metadata.bounds()));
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
                    transparency.push(
                        material.world_from_mesh,
                        entity,
                        item.item.particle,
                        Blended::Mesh(blended_meshes.len()),
                    );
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
                ipp_core::math::multiply(camera.view_projection, model),
                [r, g, b, 1.0],
                None,
            );
        }

        for (publication, placement, plots) in &plots {
            for chart in &plots.charts {
                for plot in &chart.meshes {
                    let source = &plot.geometry.meshes[plot.mesh_index];
                    let custom = plot_material(plot, |material, attributes| {
                        CustomDraw::resolve(host, publication.id, material, attributes)
                    });
                    let model = ipp_core::math::multiply(*placement, plot.render.item.model);
                    if custom
                        .as_ref()
                        .map_or(source.color[3] < 1., |c| c.blend != Blend::Opaque)
                    {
                        let entity = RenderEntity {
                            world: publication.world,
                            entity: chart.target.entity,
                            incarnation: chart.target.incarnation,
                        };
                        transparency.push(model, entity, None, Blended::Plot(blended_plots.len()));
                        blended_plots.push(Some((plot, model, custom)));
                    } else {
                        self.submit_plot(draw, plot, model, camera.view_projection, custom, false);
                    }
                }
            }
        }

        if !plots.is_empty() {
            let planes = plot_planes(&plots, camera_pose)?;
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

        for (index, visit) in surfaces.iter().enumerate() {
            transparency.push(visit.model, visit.entity, None, Blended::Surface(index));
        }
        let mut ordered = transparency.ordered().peekable();
        while let Some(item) = ordered.next() {
            match item {
                Blended::Plot(index) => {
                    let (plot, model, custom) = blended_plots[index].take().unwrap();
                    self.submit_plot(draw, plot, model, camera.view_projection, custom, true);
                }
                Blended::Surface(index) => {
                    let visit = &mut surfaces[index];
                    let selected = if lights.over_capacity()
                        && visit.child.output.kind() == OutputKind::Canvas
                    {
                        Some(surface_lights(
                            &lights,
                            output,
                            visit,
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
