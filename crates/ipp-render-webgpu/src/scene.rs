//! Prepare ordered mesh instances from one completed Camera domain.

use ipp_core::{
    HostRuntime, OutputRef, PublishedSceneTraversal, WorldPublicationId,
    math::multiply,
    systems::{
        camera::CameraPublication,
        geometry::frustum_planes,
        plot::{PlotPublication, PlotSystem},
        render::{RenderPublication, RenderSystem, plot_presentation::RenderEntity},
    },
};
pub(super) use ipp_render_scene::camera::SurfaceVisit;
use ipp_render_scene::camera::{self, Plots, plot_material};
use ipp_render_scene::lighting::{
    LightCatalog, LightSelections, Lighting, MAX_DOMAIN_LIGHTS, light_receiver,
};
use ipp_render_scene::transparency::{Blended, Transparency};

use crate::{
    assets::{MeshBuffers, TextureViews, WebGpuTexture},
    service::RenderError,
};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Instance {
    model: [f32; 16],
    tint: [f32; 4],
    options: [f32; 4],
    surface: [f32; 4],
}

impl Instance {
    pub fn rigid_unlit(&self) -> bool {
        self.surface[2] == 0.
            && self.options[0] == 0.
            && self.options[1] == 0.
            && self.tint[3] >= 0.
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct CameraUniform {
    pub projection: [f32; 16],
    eye: [f32; 4],
    ambient_count: [f32; 4],
    lights: [[[f32; 4]; 4]; MAX_DOMAIN_LIGHTS],
    shadow_matrices: [[f32; 16]; MAX_DOMAIN_LIGHTS],
    shadow_settings: [[f32; 4]; MAX_DOMAIN_LIGHTS],
}

impl CameraUniform {
    fn new(projection: [f32; 16], lighting: &Lighting) -> Self {
        Self {
            projection,
            eye: lighting.camera,
            ambient_count: lighting.ambient_count,
            lights: lighting.lights,
            shadow_matrices: lighting.shadow_matrices,
            shadow_settings: lighting.shadow_settings,
        }
    }
}

pub(super) struct Batch<'a> {
    /// Number of ordered Surfaces submitted before this batch.
    pub after_surfaces: usize,
    pub custom: Option<crate::custom_mesh::CustomDraw<'a>>,
    pub mesh: MeshBuffers,
    pub pose: MeshBuffers,
    pub blend: usize,
    pub palette: &'a [[f32; 16]],
    pub texture: Option<&'a wgpu::BindGroup>,
    pub camera: CameraUniform,
    pub first: usize,
    pub count: usize,
}

impl Batch<'_> {
    fn matches(&self, streams: &Streams<'_>, camera: &CameraUniform) -> bool {
        self.mesh.vertices == streams.mesh.vertices
            && self.pose.vertices == streams.pose.unwrap_or(streams.mesh).vertices
            && std::ptr::eq(self.palette, streams.palette)
            && self.texture == streams.texture.map(|v| &v.0)
            && self.camera == *camera
            && match (&self.custom, &streams.custom) {
                (Some(a), Some(b)) => a.matches(b),
                (None, None) => true,
                _ => false,
            }
    }
}

type Streams<'a> = ipp_render_scene::assets::MeshInputs<
    'a,
    MeshBuffers,
    TextureViews,
    crate::custom_mesh::CustomDraw<'a>,
>;

pub(super) struct CameraScene<'a> {
    pub batches: Vec<Batch<'a>>,
    pub failed: u32,
    pub surfaces: Vec<SurfaceVisit<'a>>,
    pub surface_order: Vec<usize>,
    pub projection: [f32; 16],
    pub lighting: Lighting,
    pub camera_pose: [f32; 16],
    pub shadow_grid: u32,
    pub unshadowed_lights: u32,
    pub shadow_views: Vec<(u32, [f32; 16])>,
    pub casters: Vec<Batch<'a>>,
    pub caster_instances: Vec<Instance>,
    pub plots: Vec<Plots<'a>>,
}

#[derive(Default)]
pub(super) struct Scene {
    traversal: PublishedSceneTraversal,
    lights: LightSelections,
    generated: crate::derived_meshes::DerivedMeshes,
    frame: u64,
    pub instances: Vec<Instance>,
}

impl Scene {
    pub fn begin_frame(&mut self, host: &HostRuntime, frame: u64) {
        self.frame = frame;
        self.lights.begin_frame(host, frame);
        self.generated.retain(frame);
    }

    pub fn prepare<'a>(
        &mut self,
        host: &'a HostRuntime,
        gpu: &crate::device::Graphics,
        output: OutputRef,
        publication: WorldPublicationId,
        extent: [f64; 2],
    ) -> Result<CameraScene<'a>, RenderError> {
        let camera = host
            .output(publication, output)
            .and_then(|chunk| chunk.data::<CameraPublication>())
            .ok_or(RenderError::Draw("WebGPU requires a valid Camera output"))?;
        #[cfg(feature = "instrumentation")]
        let stage = ipp_core::profiling::CpuTraceScope::new("WebGpuRenderService.lighting");
        let lights = LightCatalog::prepare(host, &mut self.traversal, output, publication, camera)
            .map_err(|_| RenderError::Draw("Invalid Camera lighting domain"))?;
        #[cfg(feature = "instrumentation")]
        drop(stage);

        let shadow_views = lights.shadow_views().collect::<Vec<_>>();
        let mut casters = Vec::new();
        let mut caster_instances = Vec::new();
        let projection = camera
            .prepare_for_extent(extent)
            .map_err(|_| RenderError::Draw("Invalid Camera projection"))?
            .view_projection;
        let camera_pose = camera
            .pose
            .render_matrix()
            .map_err(|_| RenderError::Draw("Invalid camera pose"))?;
        let mut plots = Vec::new();
        let mut sprites = Vec::new();
        let mut transparency = Transparency::new(projection);
        let mut blended_meshes = Vec::new();
        let mut blended_plots = Vec::new();
        let frustum = frustum_planes(projection);
        let lighting = lights.root();
        let state = host
            .publication(publication)
            .and_then(|p| p.chunk(RenderSystem::ID))
            .and_then(|c| c.data::<RenderPublication>())
            .map(|scene| scene.state)
            .unwrap_or_default();

        self.traversal
            .reset(host, publication, Some(output))
            .map_err(|_| RenderError::Draw("Unavailable Camera domain"))?;
        self.instances.clear();
        let mut batches: Vec<Batch<'a>> = Vec::new();
        let mut surfaces = Vec::new();
        let mut failed = 0u32;

        while let Some(visit) = self.traversal.next(host) {
            let source = visit.publication;
            let placement = visit
                .placement
                .render_matrix()
                .map_err(|_| RenderError::Draw("Invalid spatial placement"))?;
            for surface in camera::surfaces(host, &visit, &frustum, output, placement) {
                transparency.push(
                    surface.model,
                    surface.entity,
                    None,
                    Blended::Surface(surfaces.len()),
                );
                surfaces.push(surface);
            }
            if let Some(plot) = source
                .chunk(PlotSystem::ID)
                .and_then(|c| c.data::<PlotPublication>())
                && !plot.charts.is_empty()
            {
                plots.push((source, placement, plot));
            }
            let Some(scene) = source
                .chunk(RenderSystem::ID)
                .and_then(|chunk| chunk.data::<RenderPublication>())
            else {
                continue;
            };
            for item in scene
                .debug
                .iter()
                .filter(|item| state.show_all_debug_geometries || item.is_rendered)
            {
                let Some(mesh) = self.generated.debug(gpu, &item.geometry, self.frame) else {
                    failed += 1;
                    continue;
                };
                let [r, g, b] = item.color_override.unwrap_or(state.debug_geometry_color);
                generated_batch(
                    &mut batches,
                    &mut self.instances,
                    0,
                    &mesh.buffers,
                    multiply(placement, item.model),
                    [r, g, b, 1.],
                    CameraUniform::new(projection, &lighting),
                    None,
                );
            }

            for (published, entity, culled) in camera::items(&visit, scene, frustum) {
                let draw = &published.item;
                if let Some(particle) = draw.particle.filter(|p| p.sprite) {
                    let Some(model) = ipp_render_scene::particles::billboard(
                        draw,
                        camera_pose,
                        placement,
                        multiply(placement, draw.model),
                    ) else {
                        failed += 1;
                        continue;
                    };
                    let texture = if let Some(key) = draw.texture {
                        let Some(texture) = WebGpuTexture::allocation(host, source.id, key.asset)
                        else {
                            failed += 1;
                            continue;
                        };
                        Some(&texture.0)
                    } else {
                        None
                    };
                    transparency.push(
                        model,
                        entity,
                        Some(particle),
                        Blended::Sprite(sprites.len()),
                    );
                    sprites.push((
                        texture,
                        usize::from(particle.additive) + 1,
                        Instance {
                            model,
                            tint: [
                                draw.material.r,
                                draw.material.g,
                                draw.material.b,
                                -particle.opacity,
                            ],
                            options: [0.; 4],
                            surface: [0.; 4],
                        },
                    ));
                    continue;
                }
                let may_cast = !shadow_views.is_empty()
                    && (published
                        .custom
                        .as_ref()
                        .is_some_and(|c| c.casts_shadows && c.alpha_mode != 2)
                        || draw.pbr.is_some_and(|p| p.cast_shadows));
                if culled && !may_cast {
                    continue;
                }
                let Some(streams) = Streams::resolve(
                    host,
                    source.id,
                    published,
                    crate::custom_mesh::CustomDraw::resolve,
                ) else {
                    failed = failed.saturating_add(u32::from(!culled));
                    continue;
                };
                let model = multiply(placement, draw.model);
                // Only the selected candidate can contribute to the shadow atlas.
                if may_cast
                    && streams.custom.as_ref().map_or_else(
                        || draw.pbr.is_some_and(|p| p.cast_shadows),
                        |c| c.casts_shadows,
                    )
                {
                    casters.push(Batch {
                        after_surfaces: 0,
                        mesh: streams.mesh.clone(),
                        pose: streams.pose.unwrap_or(streams.mesh).clone(),
                        custom: streams.custom.clone(),
                        blend: 0,
                        palette: streams.palette,
                        texture: None,
                        camera: CameraUniform::new(projection, &lighting),
                        first: caster_instances.len(),
                        count: 1,
                    });
                    caster_instances.push(Instance {
                        model,
                        tint: [1.; 4],
                        options: [streams.weight, f32::from(draw.skinned), 0., 0.],
                        surface: [0.; 4],
                    });
                }
                if culled {
                    continue;
                }

                let selected = if lights.over_capacity()
                    && (draw.pbr.is_some()
                        || published.custom.as_ref().is_some_and(|c| c.receives_light))
                {
                    let (center, radius) = light_receiver(model, Some(streams.metadata.bounds()));
                    Some(lights.select(output, entity, center, radius, &mut self.lights))
                } else {
                    None
                };
                let instance = Instance {
                    model,
                    tint: [draw.material.r, draw.material.g, draw.material.b, 1.0],
                    options: [
                        streams.weight,
                        f32::from(draw.skinned),
                        f32::from(draw.texture_weights),
                        f32::from(draw.solid_fallback),
                    ],
                    surface: draw.pbr.map_or([0.0; 4], |p| {
                        [
                            p.metallic,
                            p.roughness,
                            1.0 + f32::from(p.receive_shadows),
                            f32::from(draw.normals),
                        ]
                    }),
                };
                if streams.custom.as_ref().is_some_and(|m| m.blended) {
                    transparency.push(
                        model,
                        entity,
                        draw.particle,
                        Blended::Mesh(blended_meshes.len()),
                    );
                    blended_meshes.push(Some((streams, instance, selected.map(Box::new))));
                } else {
                    append_mesh(
                        &mut batches,
                        &mut self.instances,
                        0,
                        streams,
                        instance,
                        CameraUniform::new(projection, selected.as_ref().unwrap_or(&lighting)),
                    );
                }
            }
        }

        for &(source, placement, plot) in &plots {
            for chart in &plot.charts {
                for item in &chart.meshes {
                    let mesh = &item.geometry.meshes[item.mesh_index];
                    let custom = plot_material(item, |material, attributes| {
                        crate::custom_mesh::CustomDraw::resolve(
                            host, source.id, material, attributes,
                        )
                    });
                    let model = multiply(placement, item.render.item.model);
                    let blended = custom.as_ref().map_or(mesh.color[3] < 1., |c| c.blended);
                    let Some(generated) = self.generated.plot(
                        gpu,
                        item,
                        custom.is_some(),
                        blended.then(|| multiply(projection, model)),
                    ) else {
                        failed += 1;
                        continue;
                    };

                    if blended {
                        let entity = RenderEntity {
                            world: source.world,
                            entity: chart.target.entity,
                            incarnation: chart.target.incarnation,
                        };
                        transparency.push(model, entity, None, Blended::Plot(blended_plots.len()));
                        blended_plots.push(Some((
                            generated.buffers.clone(),
                            model,
                            mesh.color,
                            custom,
                        )));
                    } else {
                        generated_batch(
                            &mut batches,
                            &mut self.instances,
                            0,
                            &generated.buffers,
                            model,
                            mesh.color,
                            CameraUniform::new(projection, &lighting),
                            custom,
                        );
                    }
                }
            }
        }

        let mut surface_order = Vec::with_capacity(surfaces.len());
        let camera = CameraUniform::new(projection, &lighting);
        for draw in transparency.ordered() {
            let after_surfaces = surface_order.len();
            match draw {
                Blended::Surface(index) => surface_order.push(index),
                Blended::Mesh(index) => {
                    let (streams, instance, selected) = blended_meshes[index].take().unwrap();
                    append_mesh(
                        &mut batches,
                        &mut self.instances,
                        after_surfaces,
                        streams,
                        instance,
                        CameraUniform::new(projection, selected.as_deref().unwrap_or(&lighting)),
                    );
                }
                Blended::Plot(index) => {
                    let (buffers, model, color, custom) = blended_plots[index].take().unwrap();
                    generated_batch(
                        &mut batches,
                        &mut self.instances,
                        after_surfaces,
                        &buffers,
                        model,
                        color,
                        camera,
                        custom,
                    );
                }
                Blended::Sprite(index) => {
                    let (texture, blend, instance) = sprites[index];
                    if let Some(batch) = batches.last_mut().filter(|b| {
                        b.after_surfaces == after_surfaces
                            && b.mesh.vertices == gpu.quad.vertices
                            && b.texture == texture
                            && b.blend == blend
                    }) {
                        batch.count += 1;
                    } else {
                        batches.push(Batch {
                            after_surfaces,
                            custom: None,
                            mesh: gpu.quad.clone(),
                            pose: gpu.quad.clone(),
                            blend,
                            palette: &[],
                            texture,
                            camera,
                            first: self.instances.len(),
                            count: 1,
                        });
                    }
                    self.instances.push(instance);
                }
            }
        }
        Ok(CameraScene {
            batches,
            failed,
            surfaces,
            surface_order,
            projection,
            lighting,
            camera_pose,
            plots,
            shadow_grid: lights.shadow_grid(),
            unshadowed_lights: lights.unshadowed_lights(),
            shadow_views,
            casters,
            caster_instances,
        })
    }
}

pub(super) use ipp_render_scene::assets::resource;

fn append_mesh<'a>(
    batches: &mut Vec<Batch<'a>>,
    instances: &mut Vec<Instance>,
    after_surfaces: usize,
    streams: Streams<'a>,
    instance: Instance,
    camera: CameraUniform,
) {
    if let Some(batch) = batches
        .last_mut()
        .filter(|b| b.after_surfaces == after_surfaces && b.matches(&streams, &camera))
    {
        batch.count += 1;
    } else {
        batches.push(Batch {
            after_surfaces,
            blend: usize::from(streams.custom.as_ref().is_some_and(|m| m.blended)),
            custom: streams.custom,
            mesh: streams.mesh.clone(),
            pose: streams.pose.unwrap_or(streams.mesh).clone(),
            palette: streams.palette,
            texture: streams.texture.map(|v| &v.0),
            camera,
            first: instances.len(),
            count: 1,
        });
    }
    instances.push(instance);
}

#[allow(clippy::too_many_arguments)]
fn generated_batch<'a>(
    batches: &mut Vec<Batch<'a>>,
    instances: &mut Vec<Instance>,
    after_surfaces: usize,
    mesh: &MeshBuffers,
    model: [f32; 16],
    tint: [f32; 4],
    camera: CameraUniform,
    custom: Option<crate::custom_mesh::CustomDraw<'a>>,
) {
    let blend = usize::from(custom.as_ref().map_or(tint[3] < 1., |m| m.blended));
    batches.push(Batch {
        after_surfaces,
        blend,
        custom,
        mesh: mesh.clone(),
        pose: mesh.clone(),
        palette: &[],
        texture: None,
        camera,
        first: instances.len(),
        count: 1,
    });
    instances.push(Instance {
        model,
        tint,
        options: [0.; 4],
        surface: [0., 0., 0., 1.],
    });
}
