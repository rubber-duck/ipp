//! Render membership and resource compatibility compiled outside frame evaluation.

use super::*;
use crate::world::direct_bindings::component_binding::ComponentBinding;

pub(super) struct DebugGeometryEntry {
    pub(super) entity: EntityId,
    pub(super) bounds: Option<ComponentBinding<crate::components::BoundingGeometry>>,
    pub(super) picking: Option<ComponentBinding<crate::components::PickingGeometry>>,
}

pub(super) struct LightEntry {
    light: ComponentBinding<Light>,
    model: crate::systems::hierarchy::ObjectTransformBinding,
    entity: EntityId,
}

impl LightEntry {
    pub(super) fn sample(
        &self,
        world: &WorldSimulationState,
    ) -> Option<(EntityId, [f32; 16], Light)> {
        let storage = &world.components;
        let light = *self.light.get(storage);
        if light.intensity <= 0.0 {
            return None;
        }
        Some((
            self.entity,
            self.model.borrow(world)?.ok()?.render_matrix().ok()?,
            light,
        ))
    }
}

pub(super) struct RenderEntry {
    item: RenderItem,
    transform: ComponentBinding<Transform>,
    model: crate::systems::hierarchy::ObjectTransformBinding,
    material: MaterialBinding,
    pose: Option<ComponentBinding<MeshPose>>,
    skin: Option<ComponentBinding<crate::components::Skin>>,
    soft_skin_slots: Option<usize>,
    particles: bool,
    soft_surface: bool,
}

enum MaterialBinding {
    Fixed,
    Unlit(ComponentBinding<UnlitMaterial>),
    Pbr(ComponentBinding<PbrMaterial>),
    Sprite(ComponentBinding<crate::components::ParticleSprite>),
}

impl RenderReadAccess<'_> {
    pub(super) fn compile_auxiliary_entries(
        &self,
        debug: &mut Vec<DebugGeometryEntry>,
        lights: &mut Vec<LightEntry>,
    ) {
        debug.clear();
        lights.clear();
        let storage = &self.world.components;
        for &entity in self.world.state.entities.keys() {
            let index = entity.index() as usize;
            // SAFETY: The owning RenderSystem clears these bindings together with
            // render entries before component incarnation or membership changes.
            unsafe {
                let bounds = storage
                    .bounding_geometry_ptr(index)
                    .map(|p| ComponentBinding::new(p));
                let picking = storage
                    .picking_geometry_ptr(index)
                    .map(|p| ComponentBinding::new(p));
                if bounds.is_some() || picking.is_some() {
                    debug.push(DebugGeometryEntry {
                        entity,
                        bounds,
                        picking,
                    });
                }
                if storage.transform(index).is_some()
                    && let Some(light) = storage.light_ptr(index)
                {
                    lights.push(LightEntry {
                        entity,
                        light: ComponentBinding::new(light),
                        model: crate::systems::hierarchy::ObjectTransformBinding::bind(
                            self.world, entity,
                        ),
                    });
                }
            }
        }
    }

    pub(super) fn compile_entries(&self, entries: &mut Vec<RenderEntry>) -> bool {
        entries.clear();
        let mut pending_resources = false;
        let storage = &self.world.components;
        for &entity in self.world.state.entities.keys() {
            let index = entity.index() as usize;
            let Some(&transform) = storage.transform(index) else {
                continue;
            };
            let Some(item) = self.compile_render_item(entity, transform) else {
                pending_resources |= self.render_resources_pending(entity);
                continue;
            };
            let soft_skin = storage.physics_soft_skin(index);
            let soft_skin_slots = if soft_skin.is_some_and(|skin| !skin.surface) {
                // Buffer fetches address all joint lanes, even those with zero weight.
                let Some(last) = self
                    .mesh_metadata(item.mesh)
                    .and_then(|mesh| mesh.max_joint_index())
                else {
                    pending_resources |= self.render_resources_pending(entity);
                    continue;
                };
                Some(usize::from(last) + 1)
            } else {
                None
            };

            // SAFETY: RenderSystem clears all entries synchronously before any
            // component destruction/replacement or membership change. Reads borrow
            // this World's storage; no component or asset references escape a phase.
            let entry = unsafe {
                let mut material = if item.solid_fallback {
                    MaterialBinding::Fixed
                } else if let Some(pointer) = storage.pbr_material_ptr(index) {
                    MaterialBinding::Pbr(ComponentBinding::new(pointer))
                } else if let Some(pointer) = storage.unlit_material_ptr(index) {
                    MaterialBinding::Unlit(ComponentBinding::new(pointer))
                } else {
                    MaterialBinding::Fixed
                };
                if !item.solid_fallback
                    && let Some(pointer) = storage.particle_sprite_ptr(index)
                {
                    material = MaterialBinding::Sprite(ComponentBinding::new(pointer));
                }
                RenderEntry {
                    item,
                    transform: ComponentBinding::new(storage.transform_ptr(index).unwrap()),
                    model: crate::systems::hierarchy::ObjectTransformBinding::bind(
                        self.world, entity,
                    ),
                    material,
                    pose: item
                        .pose
                        .and_then(|_| storage.mesh_pose_ptr(index))
                        .map(|p| ComponentBinding::new(p)),
                    soft_surface: soft_skin.is_some_and(|skin| skin.surface),
                    soft_skin_slots,
                    skin: storage.skin_ptr(index).map(|p| ComponentBinding::new(p)),
                    particles: storage.particle_emitter(index).is_some()
                        || storage.particle_playback(index).is_some(),
                }
            };
            entries.push(entry);
        }
        pending_resources
    }
}

impl RenderEntry {
    fn sample(&self, world: &WorldSimulationState, item: &mut RenderItem) -> Option<()> {
        let storage = &world.components;
        if self.skin.is_some_and(|s| {
            let s = s.get(storage);
            !s.runtime.valid || s.runtime.palette.is_none()
        }) {
            return None;
        }
        if let Some(required) = self.soft_skin_slots
            && crate::systems::skinning::palette(world, self.item.entity)
                .is_none_or(|palette| palette.len() < required)
        {
            return None;
        }
        item.transform = *self.transform.get(storage);
        let model = self.model.borrow(world)?.ok()?;
        let matrix = model.render_matrix().ok()?;
        if item.model != matrix {
            item.model = matrix;
            if item.pbr.is_some() || item.custom_material {
                item.normal = model.render_normal_matrix();
            }
        }
        match self.material {
            MaterialBinding::Fixed => {}
            MaterialBinding::Unlit(binding) => item.material = *binding.get(storage),
            MaterialBinding::Pbr(binding) => {
                let pbr = *binding.get(storage);
                item.material = UnlitMaterial {
                    r: pbr.r,
                    g: pbr.g,
                    b: pbr.b,
                };
                item.pbr = Some(pbr);
            }
            MaterialBinding::Sprite(binding) => {
                let sprite = binding.get(storage);
                item.material = UnlitMaterial {
                    r: sprite.r,
                    g: sprite.g,
                    b: sprite.b,
                };
            }
        }
        if let Some(pose) = self.pose {
            item.pose.as_mut().unwrap().1 = pose.get(storage).weight;
        }
        Some(())
    }

    pub(super) fn append(
        &self,
        world: &WorldSimulationState,
        items: &mut Vec<RenderItem>,
        written: &mut usize,
    ) {
        if self.soft_surface {
            let mut item = self.item;
            if self.sample(world, &mut item).is_some() {
                let skin = world
                    .components
                    .physics_soft_skin(item.entity.index() as usize)
                    .expect("compiled surface");
                for &model in &skin.faces {
                    item.model = model;
                    if item.pbr.is_some() || item.custom_material {
                        item.normal = crate::systems::geometry::GeometryShapeTransform::new(
                            model.map(f64::from),
                        )
                        .and_then(|t| t.render_normal_matrix());
                    }
                    if *written == items.len() {
                        items.push(item);
                    } else {
                        items[*written] = item;
                    }
                    *written += 1;
                }
            }
            return;
        }
        if self.particles {
            let mut item = self.item;
            if self.sample(world, &mut item).is_some() {
                crate::systems::particles::prepare_particles(world, item, items, written);
            }
            return;
        }
        if items.len() == *written {
            items.push(self.item);
        }
        let item = &mut items[*written];
        if item.entity != self.item.entity {
            *item = self.item;
        }
        if self.sample(world, item).is_some() {
            *written += 1;
        }
    }
}
