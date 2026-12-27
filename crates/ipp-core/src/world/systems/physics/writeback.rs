//! Collect changed solver outputs for one numeric invalidation before writeback.
use super::{PhysicsCharacterController, PhysicsRigidBody, controllers::CharacterMotion};
use crate::{
    ComponentValue as C, EntityId,
    components::{Transform, registry::ComponentStorage},
    systems::SystemRuntimeAccess,
};
use rapier3d::prelude::{Rotation, Vector};
use std::mem::offset_of;

#[derive(Default)]
pub(super) struct PhysicsWrites {
    plasticity: Vec<(EntityId, [f32; 3])>,
    pub(super) characters: Vec<(EntityId, CharacterMotion)>,
    vehicles: Vec<(EntityId, u32)>,
    poses: Vec<(EntityId, [f32; 3], [f32; 4])>,
    velocities: Vec<(EntityId, [f32; 3], [f32; 3])>,
    components: Vec<(EntityId, u16)>,
    fields: Vec<(EntityId, u16, u32)>,
}

impl PhysicsWrites {
    pub(super) fn pose(
        &mut self,
        storage: &ComponentStorage,
        id: EntityId,
        position: Vector,
        orientation: Option<Rotation>,
    ) {
        let Some(t) = storage.transform(id.index() as usize) else {
            return;
        };
        let position = position.to_array();
        let old_rotation = [t.qx, t.qy, t.qz, t.qw];
        let rotation = orientation.map(|q| q.to_array()).unwrap_or(old_rotation);
        if !position.iter().chain(&rotation).all(|v| v.is_finite()) {
            return;
        }
        let count = self.fields.len();
        self.changed_fields(
            id,
            C::TRANSFORM,
            [
                offset_of!(Transform, x),
                offset_of!(Transform, y),
                offset_of!(Transform, z),
            ],
            [t.x, t.y, t.z],
            position,
        );
        self.changed_fields(
            id,
            C::TRANSFORM,
            [
                offset_of!(Transform, qx),
                offset_of!(Transform, qy),
                offset_of!(Transform, qz),
                offset_of!(Transform, qw),
            ],
            old_rotation,
            rotation,
        );
        if self.fields.len() != count {
            self.components.push((id, C::TRANSFORM));
            self.poses.push((id, position, rotation));
        }
    }

    pub(super) fn velocity(
        &mut self,
        storage: &ComponentStorage,
        id: EntityId,
        linear: Vector,
        angular: Vector,
    ) {
        if !linear.is_finite() || !angular.is_finite() {
            return;
        }
        let body = storage.physics_rigid_body(id.index() as usize).unwrap();
        let linear = linear.to_array();
        let angular = angular.to_array();
        let count = self.fields.len();
        self.changed_fields(
            id,
            C::PHYSICS_RIGID_BODY,
            [
                offset_of!(PhysicsRigidBody, vx),
                offset_of!(PhysicsRigidBody, vy),
                offset_of!(PhysicsRigidBody, vz),
            ],
            [body.vx, body.vy, body.vz],
            linear,
        );
        self.changed_fields(
            id,
            C::PHYSICS_RIGID_BODY,
            [
                offset_of!(PhysicsRigidBody, wx),
                offset_of!(PhysicsRigidBody, wy),
                offset_of!(PhysicsRigidBody, wz),
            ],
            [body.wx, body.wy, body.wz],
            angular,
        );
        if self.fields.len() != count {
            self.components.push((id, C::PHYSICS_RIGID_BODY));
            self.velocities.push((id, linear, angular));
        }
    }

    fn changed_fields<const N: usize>(
        &mut self,
        id: EntityId,
        component: u16,
        offsets: [usize; N],
        before: [f32; N],
        after: [f32; N],
    ) {
        for (i, offset) in offsets.into_iter().enumerate() {
            if before[i] != after[i] {
                self.fields.push((id, component, offset as u32));
            }
        }
    }

    pub(super) fn plasticity(&mut self, storage: &ComponentStorage, id: EntityId, peaks: [f32; 3]) {
        use super::PhysicsSoftBody;
        let body = storage
            .physics_soft_body(id.index() as usize)
            .expect("live lattice");
        let old = [body.edge_set, body.bend_set, body.cell_set];
        if old != peaks {
            self.changed_fields(
                id,
                C::PHYSICS_SOFT_BODY,
                [
                    offset_of!(PhysicsSoftBody, edge_set),
                    offset_of!(PhysicsSoftBody, bend_set),
                    offset_of!(PhysicsSoftBody, cell_set),
                ],
                old,
                peaks,
            );
            self.components.push((id, C::PHYSICS_SOFT_BODY));
            self.plasticity.push((id, peaks));
        }
    }

    fn character_changes(&mut self, storage: &ComponentStorage) {
        self.characters.retain(|(id, new)| {
            let old = storage
                .physics_character_controller(id.index() as usize)
                .unwrap();
            let component = C::PHYSICS_CHARACTER_CONTROLLER;
            let count = self.fields.len();

            for (changed, offset) in [
                (
                    old.grounded != new.grounded,
                    offset_of!(PhysicsCharacterController, grounded),
                ),
                (
                    old.vertical_speed != new.vertical_speed,
                    offset_of!(PhysicsCharacterController, vertical_speed),
                ),
                (
                    old.jumping != new.jumping,
                    offset_of!(PhysicsCharacterController, jumping),
                ),
            ] {
                if changed {
                    self.fields.push((*id, component, offset as u32));
                }
            }

            if self.fields.len() == count {
                return false;
            }

            self.components.push((*id, component));
            true
        });
    }

    pub(super) fn vehicle(&mut self, id: EntityId, old: u32, new: u32) {
        if old != new {
            self.vehicles.push((id, new));
            self.components.push((id, C::PHYSICS_VEHICLE_CONTROLLER));
            self.fields.push((
                id,
                C::PHYSICS_VEHICLE_CONTROLLER,
                offset_of!(super::PhysicsVehicleController, contacts) as u32,
            ));
        }
    }

    pub(super) fn apply(&mut self, runtime: &mut SystemRuntimeAccess<'_>) {
        self.character_changes(&runtime.world.components);

        if self.fields.is_empty() {
            return;
        }
        runtime.before_absolute_writes(&self.fields);
        runtime.before_numeric_update(&self.components);
        for (id, peaks) in self.plasticity.drain(..) {
            let b = runtime
                .world
                .components
                .physics_soft_body_mut(id.index() as usize)
                .expect("live lattice");
            [b.edge_set, b.bend_set, b.cell_set] = peaks;
        }
        for (id, motion) in self.characters.drain(..) {
            let controller = runtime
                .world
                .components
                .physics_character_controller_mut(id.index() as usize)
                .unwrap();
            controller.grounded = motion.grounded;
            controller.vertical_speed = motion.vertical_speed;
            controller.jumping = motion.jumping;
        }
        for (id, contacts) in self.vehicles.drain(..) {
            runtime
                .world
                .components
                .physics_vehicle_controller_mut(id.index() as usize)
                .unwrap()
                .contacts = contacts;
        }
        for (id, position, rotation) in self.poses.drain(..) {
            let t = runtime
                .world
                .components
                .transform_mut(id.index() as usize)
                .unwrap();
            [t.x, t.y, t.z] = position;
            [t.qx, t.qy, t.qz, t.qw] = rotation;
        }
        for (id, linear, angular) in self.velocities.drain(..) {
            let b = runtime
                .world
                .components
                .physics_rigid_body_mut(id.index() as usize)
                .unwrap();
            [b.vx, b.vy, b.vz] = linear;
            [b.wx, b.wy, b.wz] = angular;
        }
        self.components.clear();
        self.fields.clear();
    }
}
