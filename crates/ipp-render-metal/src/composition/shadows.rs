//! Spot light atlas preparation and shadow caster submission.

use ipp_core::{
    HostRuntime,
    systems::render::{RenderPublication, RenderSystem},
};
use std::rc::Rc;

use super::{DrawResources, MetalRenderError, MetalRenderService, OutputSource, mesh::mesh_draw};
use crate::{
    custom_mesh::CustomDraw,
    device::{Blend, MeshStreams, Object},
    lighting::{LightCatalog, Lighting, SHADOW_TILE},
};

impl MetalRenderService {
    pub(super) fn shadow_pass(
        &mut self,
        host: &HostRuntime,
        source: OutputSource,
        lights: &LightCatalog,
        draw: &mut DrawResources<'_>,
    ) -> Result<Option<Rc<Object>>, MetalRenderError> {
        draw.frame.statistics.unshadowed_lights += lights.unshadowed_lights();
        let grid = lights.shadow_grid();
        if grid == 0 {
            return Ok(None);
        }
        let size = grid * SHADOW_TILE;
        let atlas = self
            .shadows
            .get_mut(&source.output)
            .filter(|(extent, _, _)| *extent == size)
            .map(|(_, frame, atlas)| {
                *frame = self.frame_number;
                atlas.clone()
            });
        let atlas = match atlas {
            Some(atlas) => atlas,
            None => {
                let atlas = Rc::new(self.device.shadow_texture(size).ok_or_else(|| {
                    MetalRenderError::Device("could not allocate spotlight shadow atlas".into())
                })?);
                self.shadows
                    .insert(source.output, (size, self.frame_number, atlas.clone()));
                atlas
            }
        };

        #[cfg(feature = "instrumentation")]
        draw.frame
            .gpu_scope(crate::MetalGpuScope::Shadow, source.output.world(), None);
        if !draw.frame.shadow(&atlas) {
            return Err(MetalRenderError::Device(
                "could not encode shadow atlas".into(),
            ));
        }
        let mut has_custom_inputs = false;
        for (tile, view) in lights.shadow_views() {
            draw.frame.shadow_tile(
                tile % grid * SHADOW_TILE,
                tile / grid * SHADOW_TILE,
                SHADOW_TILE,
            );
            self.traversal
                .reset(host, source.publication, Some(source.output))
                .map_err(|_| MetalRenderError::InvalidCamera)?;
            while let Some(visit) = self.traversal.next(host) {
                let Some(scene) = visit
                    .publication
                    .chunk(RenderSystem::ID)
                    .and_then(|chunk| chunk.data::<RenderPublication>())
                else {
                    continue;
                };
                let placement = visit
                    .placement
                    .render_matrix()
                    .map_err(|_| MetalRenderError::InvalidCamera)?;
                for item in &scene.items {
                    if item.item.particle.is_some_and(|particle| particle.sprite) {
                        continue;
                    }
                    let pbr_casts = item.item.pbr.is_some_and(|pbr| pbr.cast_shadows);
                    if !pbr_casts && item.custom.is_none() {
                        continue;
                    }
                    let Some((bindings, mut material, _)) =
                        mesh_draw(host, visit.publication.id, view, placement, item)
                    else {
                        continue;
                    };
                    if !bindings
                        .custom
                        .as_ref()
                        .map_or(pbr_casts, |custom| custom.casts_shadows)
                    {
                        continue;
                    }
                    if let Some(custom) = &bindings.custom {
                        custom.configure(&mut material);
                        if !has_custom_inputs {
                            draw.frame.lighting(&Lighting::default());
                            has_custom_inputs = true;
                        }
                    }
                    if !draw.frame.draw(
                        MeshStreams {
                            mesh: bindings.mesh,
                            pose: bindings.pose,
                            joints: bindings.palette,
                        },
                        None,
                        &[material],
                        Blend::Opaque,
                        bindings.custom.as_ref().map(CustomDraw::parameters),
                    ) {
                        draw.summary.fail();
                    } else {
                        draw.frame.statistics.shadow_draw_calls += 1;
                    }
                }
            }
        }
        Ok(Some(atlas))
    }
}
