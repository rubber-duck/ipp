use super::{PhysicsRigidBody, joint};
use crate::{
    EntityId,
    components::{Transform, registry::ComponentStorage},
};
use rapier3d::prelude::*;
use std::collections::BTreeMap;

pub(super) enum JointHandle {
    Impulse(ImpulseJointHandle),
    Multibody(MultibodyJointHandle),
}

#[derive(Default)]
pub(super) struct PhysicsSimulation {
    pub(super) engine: PhysicsWorld,
    pub(super) callbacks: super::callbacks::RuntimeCallbacks,
    pub(super) events: super::events::PhysicsEvents,
    pub(super) pose_drives: BTreeMap<EntityId, super::controllers::PoseDrive>,
    pub(super) character_drives: BTreeMap<EntityId, super::controller_settings::CharacterDrive>,
    pub(super) character_reports: BTreeMap<EntityId, serde_json::Value>,
    pub(super) vehicles: BTreeMap<EntityId, super::controllers::Vehicle>,
    pub(super) writes: super::writeback::PhysicsWrites,
    pub(super) kinematic_targets: Vec<(RigidBodyHandle, Pose, Pose)>,
    pub(super) suspended: std::collections::BTreeSet<EntityId>,
    pub(super) bodies: BTreeMap<EntityId, RigidBodyHandle>,
    pub(super) colliders: BTreeMap<EntityId, (Option<RigidBodyHandle>, ColliderHandle)>,
    pub(super) joints: BTreeMap<EntityId, (RigidBodyHandle, RigidBodyHandle, JointHandle)>,
    pub(super) fragments: BTreeMap<EntityId, super::topology::SoftFragments>,
}

/// Generation-bearing scene owner of an ordinary or soft collision mesh.
pub(super) fn collider_owner(world: &PhysicsWorld, collider: &Collider) -> Option<EntityId> {
    if collider.user_data != 0 {
        return Some(EntityId::from_bits(collider.user_data as u64));
    }
    let proxy = world.bodies.get(collider.parent()?)?;
    proxy.soft_body()?;
    (proxy.user_data != 0).then(|| EntityId::from_bits(proxy.user_data as u64))
}

impl PhysicsSimulation {
    pub(super) fn forget_body(&mut self, id: EntityId) {
        self.suspended.remove(&id);
        self.remove_body(id);
    }

    pub(super) fn remove_body(&mut self, id: EntityId) {
        if let Some(h) = self.bodies.remove(&id) {
            self.pose_drives.remove(&id);
            self.vehicles.remove(&id);
            self.engine.remove_body(h);
        }
    }

    pub(super) fn remove_collider(&mut self, id: EntityId) {
        self.callbacks.remove(id);
        if let Some((_, h)) = self.colliders.remove(&id) {
            self.events.retire(h, id);
            self.engine.remove_collider(h);
        }
    }

    pub(super) fn remove_joint(&mut self, id: EntityId) {
        if let Some((_, _, h)) = self.joints.remove(&id) {
            match h {
                JointHandle::Impulse(h) => {
                    self.engine.remove_impulse_joint(h);
                }
                JointHandle::Multibody(h) => self.engine.remove_multibody_joint(h),
            }
        }
    }

    pub(super) fn remove_soft(&mut self, id: EntityId) {
        if let Some(fragments) = self.fragments.remove(&id) {
            for piece in fragments.handles.into_iter().rev() {
                for mesh in self.engine.soft_bodies[piece].meshes() {
                    self.events.retire(mesh.collider(), id);
                }
                self.engine.remove_soft_body(piece);
            }
        }
    }

    pub(super) fn sync_body(
        &mut self,
        id: EntityId,
        d: &PhysicsRigidBody,
        t: &Transform,
        settings_changed: bool,
    ) -> bool {
        let q = Rotation::from_xyzw(t.qx, t.qy, t.qz, t.qw);
        let magnitude = [t.qx, t.qy, t.qz, t.qw]
            .into_iter()
            .map(f32::abs)
            .fold(0., f32::max);
        let rotation = Rotation::from_array(q.to_array().map(|v| v / magnitude)).normalize();
        let pose = Pose::from_parts(Vector::new(t.x, t.y, t.z), rotation);
        let kind = match d.kind {
            1 => RigidBodyType::Fixed,
            2 => RigidBodyType::KinematicPositionBased,
            3 => RigidBodyType::KinematicVelocityBased,
            _ => RigidBodyType::Dynamic,
        };
        let created = !self.bodies.contains_key(&id);
        let h = *self.bodies.entry(id).or_insert_with(|| {
            self.engine.insert_body(
                RigidBodyBuilder::new(kind)
                    .pose(pose)
                    .user_data(id.to_bits() as u128),
            )
        });
        if settings_changed || created {
            let settings: super::body_settings::BodySettings =
                super::body_settings::options(&d.options).expect("validated rigid body");
            settings.apply(&mut self.engine.bodies[h]);
        }
        let body = &self.engine.bodies[h];
        let current = *body.position();
        // Rapier derives kinematic angular velocity from the quaternion delta.
        // Equivalent antipodal keys must take the short arc, including at a loop seam.
        let aligned = if current.rotation.dot(rotation) < 0.0 {
            -rotation
        } else {
            rotation
        };
        let pose_changed = current.translation != pose.translation
            || (current.rotation != q && !current.rotation.abs_diff_eq(aligned, 1e-7));
        let linear = Vector::new(d.vx, d.vy, d.vz);
        let angular = Vector::new(d.wx, d.wy, d.wz);
        let accepts_velocity = matches!(
            kind,
            RigidBodyType::Dynamic | RigidBodyType::KinematicVelocityBased
        );
        if pose_changed && kind == RigidBodyType::KinematicPositionBased {
            let target = Pose::from_parts(pose.translation, aligned);
            self.kinematic_targets.push((h, current, target));
        }
        if body.body_type() == kind
            && (!pose_changed || kind == RigidBodyType::KinematicPositionBased)
            && (!accepts_velocity || (body.linvel() == linear && body.angvel() == angular))
            && body.linear_damping() == d.linear_damping
            && body.angular_damping() == d.angular_damping
            && body.gravity_scale() == d.gravity_scale
            && body.is_ccd_enabled() == d.ccd
        {
            return created;
        }
        let body = &mut self.engine.bodies[h];
        body.set_body_type(kind, true);
        if pose_changed && kind != RigidBodyType::KinematicPositionBased {
            // Queries and controllers can run before the next fixed step. Keep Rapier's query tree in sync without consuming its collision change tracking.
            body.set_position(pose, true);
            for &handle in body.colliders() {
                let collider = &mut self.engine.colliders[handle];
                let parent_offset = *collider.position_wrt_parent().expect("attached collider");
                collider.set_position(pose * parent_offset);
                self.engine.broad_phase.set_aabb(
                    &self.engine.integration_parameters,
                    handle,
                    collider.compute_aabb(),
                );
            }
        }
        if accepts_velocity {
            body.set_linvel(linear, true);
            body.set_angvel(angular, true);
        }
        body.set_linear_damping(d.linear_damping);
        body.set_angular_damping(d.angular_damping);
        body.set_gravity_scale(d.gravity_scale, true);
        body.enable_ccd(d.ccd);
        created
    }

    pub(super) fn sync_collider(
        &mut self,
        id: EntityId,
        storage: &ComponentStorage,
        extensions: &super::PhysicsExtensions,
    ) {
        let d = storage.physics_collider(id.index() as usize).unwrap();
        let owner = if d.body.to_bits() == 0 {
            id
        } else {
            d.body
        };
        let parent = if d.standalone {
            None
        } else {
            self.bodies.get(&owner).copied()
        };
        if self
            .colliders
            .get(&id)
            .is_some_and(|entry| entry.0 == parent)
        {
            return;
        }
        self.remove_collider(id);
        if (d.standalone || parent.is_some())
            && let Ok((builder, callback)) = d.build(id, extensions)
        {
            let handle = self
                .engine
                .insert_collider(builder.user_data(u128::from(id.to_bits())), parent);
            self.engine.broad_phase.set_aabb(
                &self.engine.integration_parameters,
                handle,
                self.engine.colliders[handle].compute_aabb(),
            );
            if let Some(callback) = callback {
                self.callbacks.insert(id, handle, callback);
            }
            self.colliders.insert(id, (parent, handle));
        }
    }

    pub(super) fn sync_joint(&mut self, id: EntityId, storage: &ComponentStorage) {
        let d = storage.physics_joint(id.index() as usize).unwrap();
        let endpoint = |id: &EntityId, p: u32, c: u32| {
            if let Some(&h) = self.bodies.get(id) {
                return (p == 0 && c == 0).then_some(h);
            }
            let h = self.fragments.get(id)?.handles.get(p as usize)?;
            self.engine.soft_bodies[*h].cluster_proxy(c)
        };
        let endpoints =
            endpoint(&d.body1, d.piece1, d.cluster1).zip(endpoint(&d.body2, d.piece2, d.cluster2));
        if self.joints.get(&id).map(|(a, b, _)| (*a, *b)) == endpoints {
            return;
        }
        self.remove_joint(id);
        if let Some((a, b)) = endpoints
            && let Ok(j) = joint::build(&d.joint)
        {
            let handle = if d.multibody {
                let handle = if d.kinematic {
                    self.engine.multibody_joints.insert_kinematic(a, b, j, true)
                } else {
                    self.engine.insert_multibody_joint(a, b, j)
                };
                let Some(h) = handle else {
                    return;
                };
                JointHandle::Multibody(h)
            } else {
                JointHandle::Impulse(self.engine.insert_impulse_joint(a, b, j))
            };
            self.joints.insert(id, (a, b, handle));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinematic_targets_cross_the_quaternion_seam_on_the_short_arc() {
        let mut simulation = PhysicsSimulation::default();
        let entity = EntityId::from_bits(2);
        let body = PhysicsRigidBody {
            kind: 2,
            ..Default::default()
        };
        let start = Transform {
            qy: 1.,
            qw: 0.,
            ..Default::default()
        };
        simulation.sync_body(entity, &body, &start, true);

        let end = Transform {
            qy: -0.01_f32.cos(),
            qw: 0.01_f32.sin(),
            ..Default::default()
        };
        simulation.sync_body(entity, &body, &end, false);

        let [(_, from, to)] = simulation.kinematic_targets.as_slice() else {
            panic!("expected one moving rail guide");
        };
        let angular_step = (to.rotation * from.rotation.inverse()).to_scaled_axis();
        assert!((angular_step.y - 0.02).abs() < 1e-5, "{angular_step:?}");
    }
}
