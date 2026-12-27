use super::system_state::PhysicsSimulation;
use crate::{
    ComponentValue, EntityId,
    components::{Transform, schema::ComponentLifecycle},
    systems::SystemRuntimeAccess,
};
use ipp_schema_derive::SchemaComponent;
use std::collections::BTreeSet;

/// Weighted mesh deformation. Mesh palette slots address the first MAX_SKIN_JOINTS lattice particles.
#[derive(Debug, Default, SchemaComponent)]
#[repr(C)]
pub struct PhysicsSoftSkin {
    /// Entity containing the World-space rest lattice.
    pub body: EntityId,
    /// Publish one canonical unit triangle per live boundary face.
    pub surface: bool,
    #[schema(ignore)]
    pub(crate) faces: Vec<[f32; 16]>,
    /// Evaluated mesh-local translations; never serialized as authored fields.
    #[schema(ignore)]
    pub(crate) palette: Vec<[f32; 16]>,
}

impl Clone for PhysicsSoftSkin {
    fn clone(&self) -> Self {
        Self {
            body: self.body,
            surface: self.surface,
            faces: Vec::new(),
            palette: Vec::new(),
        }
    }
}

impl PartialEq for PhysicsSoftSkin {
    fn eq(&self, other: &Self) -> bool {
        self.body == other.body && self.surface == other.surface
    }
}

impl ComponentLifecycle for PhysicsSoftSkin {
    fn required_components() -> &'static [u16] {
        &[ComponentValue::TRANSFORM]
    }

    fn accepts_null_entity(_: u32) -> bool {
        true
    }
}

impl PhysicsSimulation {
    pub(super) fn update_skins(
        &self,
        skins: &BTreeSet<EntityId>,
        runtime: &mut SystemRuntimeAccess<'_>,
        refresh: bool,
    ) {
        for &id in skins {
            let index = id.index() as usize;
            let eligible = runtime.world.state.links.parent(id).is_none()
                && runtime.world.components.transform(index) == Some(&Transform::default());
            let skin = runtime
                .world
                .components
                .physics_soft_skin_mut(index)
                .unwrap();
            // Parenting and transforms can change outside a physics command.
            // Lost eligibility clears the output. Regaining it must repopulate it.
            if !refresh && eligible && (!skin.palette.is_empty() || !skin.faces.is_empty()) {
                continue;
            }

            skin.palette.clear();
            skin.faces.clear();
            if eligible && let Some(fragments) = self.fragments.get(&skin.body) {
                if skin.surface {
                    for &handle in &fragments.handles {
                        let body = &self.engine.soft_bodies[handle];
                        for face in body.boundary() {
                            let [a, b, c] = face.map(|i| body.particle_position(i as usize));
                            let u = b - a;
                            let v = c - a;
                            if let Some(n) = u.cross(v).try_normalize() {
                                skin.faces.push([
                                    u.x, u.y, u.z, 0., v.x, v.y, v.z, 0., n.x, n.y, n.z, 0., a.x,
                                    a.y, a.z, 1.,
                                ]);
                            }
                        }
                    }
                    continue;
                }
                for (&(handle, i), rest) in fragments
                    .original
                    .iter()
                    .zip(&fragments.rest)
                    .take(crate::MAX_SKIN_JOINTS)
                {
                    let delta =
                        self.engine.soft_bodies[handle].particle_position(i as usize) - *rest;
                    if !delta.is_finite() {
                        skin.palette.clear();
                        break;
                    }
                    let [x, y, z] = delta.to_array();
                    skin.palette
                        .push([1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., x, y, z, 1.]);
                }
            }
        }
    }
}
