//! Ordered solver operations admitted on the World command lane.
use super::{
    geometry::{pose, require, vector},
    system_state::{JointHandle, PhysicsSimulation},
    topology::{Edit, PhysicsAction},
    world_settings::PhysicsWorldSettings,
};
use crate::{EntityId, ErrorReason, systems::SystemRuntimeAccess};
use rapier3d::prelude::*;
use serde::Deserialize;

pub(super) type V = [f32; 3];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LocalParticle {
    piece: usize,
    revision: u32,
}

pub(super) fn entity(text: &str) -> Result<EntityId, ErrorReason> {
    text.parse::<u64>()
        .map(EntityId::from_bits)
        .map_err(|_| ErrorReason::InvalidEntity)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Load {
    Force,
    Impulse,
    Torque,
    TorqueImpulse,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(super) enum Operation {
    World {
        settings: Box<PhysicsWorldSettings>,
    },
    Load {
        mode: Load,
        value: V,
        point: Option<V>,
    },
    ClearLoads,
    Sleep {
        sleeping: bool,
    },
    ParticleLoad {
        local: Option<LocalParticle>,
        particle: usize,
        value: V,
        #[serde(default)]
        impulse: bool,
    },
    ParticleAttachment {
        local: Option<LocalParticle>,
        particle: usize,
        body: Option<String>,
    },
    ParticleState {
        local: Option<LocalParticle>,
        particle: usize,
        position: Option<V>,
        velocity: Option<V>,
        damaged: Option<bool>,
    },
    SoftLoad {
        #[serde(default)]
        piece: usize,
        value: V,
        #[serde(default)]
        impulse: bool,
    },
    TearResistance {
        #[serde(default)]
        piece: usize,
        revision: u32,
        edge: Option<usize>,
        cell: Option<usize>,
        resistance: f32,
    },
    ClusterTarget {
        #[serde(default)]
        piece: usize,
        cluster: u32,
        pinned: Option<bool>,
        position: Option<V>,
        #[serde(default = "super::geometry::identity")]
        rotation: [f32; 4],
        stiffness: Option<f32>,
        tear_resistance: Option<f32>,
    },
    ArticulationVelocity {
        values: Vec<f32>,
    },
    ArticulationDisplacement {
        values: Vec<f32>,
    },
    CoupleJoints {
        other: String,
        axis: usize,
        other_axis: usize,
        coefficient: f32,
        offset: f32,
    },
    ArticulationSettings {
        damping: Option<Vec<f32>>,
        armature: Option<Vec<f32>>,
        frictions: Option<Vec<f32>>,
        self_contacts: Option<bool>,
    },
    SoftImpulseAtPoint {
        #[serde(default)]
        piece: usize,
        point: V,
        impulse: V,
        radius: f32,
    },
    SoftRadialImpulse {
        #[serde(default)]
        piece: usize,
        center: V,
        magnitude: f32,
        radius: f32,
    },
    ClusterCreate {
        #[serde(default)]
        piece: usize,
        revision: u32,
        particles: Vec<u32>,
    },
    ClusterRemove {
        #[serde(default)]
        piece: usize,
        revision: u32,
        cluster: u32,
    },
    SoftSettings {
        #[serde(default)]
        piece: usize,
        material: Option<super::soft_body::ConstraintMaterial>,
        volume_factor: Option<f32>,
        volume_preservation: Option<bool>,
        enabled: Option<bool>,
        pgs_iterations: Option<usize>,
    },
    CharacterJump {
        speed: f32,
    },
    ResetController,
    ClearCouplings,
    #[serde(untagged)]
    Surface(Edit),
}

impl PhysicsSimulation {
    pub(super) fn apply_action(
        &mut self,
        action: &PhysicsAction,
        op: Operation,
        runtime: &mut SystemRuntimeAccess<'_>,
    ) -> Result<(u32, u32), ErrorReason> {
        let id = action.body;
        let displacement = matches!(op, Operation::ArticulationDisplacement { .. });
        match op {
            Operation::World {
                ..
            } => unreachable!("World settings handled by the System"),
            Operation::Load {
                mode,
                value,
                point,
            } => {
                let v = vector(value)?;
                let point = point.map(vector).transpose()?;
                let h = *self.bodies.get(&id).ok_or(ErrorReason::InvalidEntity)?;
                let body = &mut self.engine.bodies[h];
                require(body.is_dynamic())?;
                match (mode, point) {
                    (Load::Force, None) => body.add_force(v, true),
                    (Load::Force, Some(p)) => body.add_force_at_point(v, p, true),
                    (Load::Impulse, None) => body.apply_impulse(v, true),
                    (Load::Impulse, Some(p)) => body.apply_impulse_at_point(v, p, true),
                    (Load::Torque, None) => body.add_torque(v, true),
                    (Load::TorqueImpulse, None) => body.apply_torque_impulse(v, true),
                    _ => return Err(ErrorReason::InvalidValue),
                }
                self.writes
                    .velocity(&runtime.world.components, id, body.linvel(), body.angvel());
                self.writes.apply(runtime);
            }
            Operation::ClearLoads => {
                if let Some(&h) = self.bodies.get(&id) {
                    let body = &mut self.engine.bodies[h];
                    body.reset_forces(true);
                    body.reset_torques(true);
                } else if let Some(f) = self.fragments.get(&id) {
                    for &h in &f.handles {
                        self.engine.soft_bodies[h].reset_forces(true);
                    }
                } else {
                    return Err(ErrorReason::InvalidEntity);
                }
            }
            Operation::Sleep {
                sleeping,
            } => {
                let h = *self.bodies.get(&id).ok_or(ErrorReason::InvalidEntity)?;
                let b = &mut self.engine.bodies[h];
                if sleeping {
                    b.sleep();
                } else {
                    b.wake_up(true);
                }
                self.writes
                    .velocity(&runtime.world.components, id, b.linvel(), b.angvel());
                self.writes.apply(runtime);
            }
            Operation::ParticleLoad {
                local,
                particle,
                value,
                impulse,
            } => {
                let (h, i) = self.particle(id, particle, local)?;
                let b = &mut self.engine.soft_bodies[h];
                let v = vector(value)?;
                if impulse {
                    b.apply_particle_impulse(i, v, true);
                } else {
                    b.add_particle_force(i, v, true);
                }
            }
            Operation::ParticleAttachment {
                local,
                particle,
                body,
            } => {
                let (h, i) = self.particle(id, particle, local)?;
                let b = &mut self.engine.soft_bodies[h];
                if let Some(target) = body {
                    let handle = *self
                        .bodies
                        .get(&entity(&target)?)
                        .ok_or(ErrorReason::InvalidEntity)?;
                    b.attach_particle(i, handle, &self.engine.bodies);
                } else {
                    b.detach_particle(i);
                }
                b.wake_up();
            }
            Operation::ParticleState {
                local,
                particle,
                position,
                velocity,
                damaged,
            } => {
                let (h, i) = self.particle(id, particle, local)?;
                let p = position.map(vector).transpose()?;
                let v = velocity.map(vector).transpose()?;
                let b = &mut self.engine.soft_bodies[h];
                if let Some(p) = p {
                    b.set_particle_position(i, p);
                }
                if let Some(v) = v {
                    b.set_particle_velocity(i, v);
                }
                if let Some(d) = damaged {
                    b.set_particle_damaged(i, d);
                }
                b.wake_up();
            }
            Operation::SoftLoad {
                piece,
                value,
                impulse,
            } => {
                let h = self.piece(id, piece)?;
                let b = &mut self.engine.soft_bodies[h];
                let v = vector(value)?;
                if impulse {
                    b.apply_impulse(v, true);
                } else {
                    b.add_force(v, true);
                }
            }
            Operation::TearResistance {
                piece,
                revision,
                edge,
                cell,
                resistance,
            } => {
                let h = self.piece(id, piece)?;
                require(
                    self.fragments[&id].revision == revision
                        && resistance.is_finite()
                        && resistance >= 0.,
                )?;
                let b = &mut self.engine.soft_bodies[h];
                match (edge, cell) {
                    (Some(i), None) if i < b.edges().len() => {
                        b.set_edge_tear_resistance(i, resistance)
                    }
                    (None, Some(i)) if i < b.cells().len() => {
                        b.set_cell_tear_resistance(i, resistance)
                    }
                    _ => return Err(ErrorReason::InvalidValue),
                }
            }
            Operation::ClusterTarget {
                piece,
                cluster,
                pinned,
                position,
                rotation,
                stiffness,
                tear_resistance,
            } => {
                let h = self.piece(id, piece)?;
                let b = &mut self.engine.soft_bodies[h];
                require(
                    b.cluster(cluster).is_some_and(|c| c.is_live())
                        && [stiffness, tear_resistance]
                            .into_iter()
                            .flatten()
                            .all(|v| v.is_finite() && v >= 0.),
                )?;
                let target = position.map(|p| pose(p, rotation)).transpose()?;
                if let Some(v) = pinned {
                    b.set_cluster_pinned(cluster, v);
                }
                if let Some(p) = target {
                    b.set_cluster_kinematic_target(cluster, p);
                }
                if let Some(v) = stiffness {
                    b.set_cluster_stiffness_scale(cluster, v);
                }
                if let Some(v) = tear_resistance {
                    b.set_cluster_tear_resistance(cluster, v);
                }
                b.wake_up();
            }
            Operation::ArticulationVelocity {
                values,
            }
            | Operation::ArticulationDisplacement {
                values,
            } => {
                let h = self.multibody_handle(id)?;
                let (m, _) = self
                    .engine
                    .multibody_joints
                    .get_mut(h)
                    .ok_or(ErrorReason::InvalidEntity)?;
                require(values.len() == m.ndofs() && values.iter().all(|v| v.is_finite()))?;
                if displacement {
                    m.apply_displacements(&values);
                    m.forward_kinematics(&self.engine.bodies, true);
                    m.update_rigid_bodies(&mut self.engine.bodies, true);
                } else {
                    m.generalized_velocity_mut().copy_from_slice(&values);
                }
                for link in m.links() {
                    let b = &mut self.engine.bodies[link.rigid_body_handle()];
                    b.wake_up(true);
                    let owner = EntityId::from_bits(b.user_data as u64);
                    if self.bodies.get(&owner) != Some(&link.rigid_body_handle()) {
                        continue;
                    }
                    self.writes.pose(
                        &runtime.world.components,
                        owner,
                        b.translation(),
                        Some(*b.rotation()),
                    );
                    self.writes
                        .velocity(&runtime.world.components, owner, b.linvel(), b.angvel());
                }
                self.writes.apply(runtime);
            }
            Operation::CoupleJoints {
                other,
                axis,
                other_axis,
                coefficient,
                offset,
            } => {
                require(
                    axis < 6 && other_axis < 6 && coefficient.is_finite() && offset.is_finite(),
                )?;
                let h = self.multibody_handle(id)?;
                let other = self.multibody_handle(entity(&other)?)?;
                let (m1, l1) = self
                    .engine
                    .multibody_joints
                    .get(h)
                    .ok_or(ErrorReason::InvalidEntity)?;
                let (m2, l2) = self
                    .engine
                    .multibody_joints
                    .get(other)
                    .ok_or(ErrorReason::InvalidEntity)?;
                require(std::ptr::eq(m1, m2) && (l1, axis) != (l2, other_axis))?;
                let dof = |link: usize, axis: usize| -> Result<usize, ErrorReason> {
                    let locks = m1.link(link).unwrap().joint.data.locked_axes.bits();
                    require(locks & (1 << axis) == 0)?;
                    Ok((0..axis).filter(|i| locks & (1 << i) == 0).count())
                };
                let coupling = MultibodyDofCoupling {
                    link1: l1,
                    link2: l2,
                    dof1: dof(l1, axis)?,
                    dof2: dof(l2, other_axis)?,
                    axis1: axis,
                    axis2: other_axis,
                    coeff: coefficient,
                    offset,
                };
                self.engine
                    .multibody_joints
                    .get_mut(h)
                    .unwrap()
                    .0
                    .add_dof_coupling(coupling);
            }
            Operation::ClusterCreate {
                piece,
                revision,
                particles,
            } => {
                let h = self.piece(id, piece)?;
                require(
                    revision == self.fragments[&id].revision
                        && !particles.is_empty()
                        && particles
                            .iter()
                            .all(|&p| (p as usize) < self.engine.soft_bodies[h].num_particles()),
                )?;
                self.engine
                    .add_soft_body_cluster(h, &particles)
                    .ok_or(ErrorReason::InvalidValue)?;
                let f = self.fragments.get_mut(&id).unwrap();
                f.revision = f.revision.wrapping_add(1);
                return Ok((f.revision, f.handles.len() as u32));
            }
            Operation::ClusterRemove {
                piece,
                revision,
                cluster,
            } => {
                let h = self.piece(id, piece)?;
                let b = &self.engine.soft_bodies[h];
                require(
                    revision == self.fragments[&id].revision
                        && cluster != 0
                        && b.cluster(cluster).is_some_and(|c| {
                            c.particles().iter().all(|p| {
                                b.live_clusters()
                                    .any(|(i, other)| i != cluster && other.particles().contains(p))
                            })
                        }),
                )?;
                self.engine
                    .remove_soft_body_cluster(h, cluster)
                    .ok_or(ErrorReason::InvalidValue)?;
                let f = self.fragments.get_mut(&id).unwrap();
                f.revision = f.revision.wrapping_add(1);
                return Ok((f.revision, f.handles.len() as u32));
            }
            Operation::ArticulationSettings {
                damping,
                armature,
                frictions,
                self_contacts,
            } => {
                let h = self.multibody_handle(id)?;
                let (m, _) = self
                    .engine
                    .multibody_joints
                    .get_mut(h)
                    .ok_or(ErrorReason::InvalidEntity)?;
                require([&damping, &armature, &frictions].iter().all(|opt| {
                    opt.as_ref().is_none_or(|v| {
                        v.len() == m.ndofs() && v.iter().all(|x| x.is_finite() && *x >= 0.)
                    })
                }))?;
                if let Some(v) = damping {
                    m.damping_mut().copy_from_slice(&v);
                }
                if let Some(v) = armature {
                    m.armature_mut().copy_from_slice(&v);
                }
                if let Some(v) = frictions {
                    m.frictions_mut().copy_from_slice(&v);
                }
                if let Some(v) = self_contacts {
                    m.set_self_contacts_enabled(v);
                }
            }
            Operation::SoftImpulseAtPoint {
                piece,
                point,
                impulse,
                radius,
            } => {
                let h = self.piece(id, piece)?;
                require(radius.is_finite() && radius > 0.)?;
                self.engine.soft_bodies[h].apply_impulse_at_point(
                    vector(impulse)?,
                    vector(point)?,
                    radius,
                    true,
                );
            }
            Operation::SoftRadialImpulse {
                piece,
                center,
                magnitude,
                radius,
            } => {
                let h = self.piece(id, piece)?;
                require(magnitude.is_finite() && radius.is_finite() && radius > 0.)?;
                self.engine.soft_bodies[h].apply_radial_impulse(
                    vector(center)?,
                    magnitude,
                    radius,
                    true,
                );
            }
            Operation::SoftSettings {
                piece,
                material,
                volume_factor,
                volume_preservation,
                enabled,
                pgs_iterations,
            } => {
                let h = self.piece(id, piece)?;
                let b = &mut self.engine.soft_bodies[h];
                require(
                    volume_factor.is_none_or(|v| v.is_finite() && v > 0.)
                        && pgs_iterations.is_none_or(|v| v <= 256),
                )?;
                if let Some(m) = material {
                    let mut next = *b.material();
                    m.apply(&mut next)?;
                    b.set_material(next);
                }
                if let Some(v) = volume_factor {
                    b.set_volume_factor(v);
                }
                if let Some(v) = volume_preservation {
                    b.enable_volume_preservation(v);
                }
                if let Some(v) = enabled {
                    b.set_enabled(v);
                }
                if let Some(v) = pgs_iterations {
                    b.set_additional_pgs_iterations(v);
                }
                b.wake_up();
            }
            Operation::CharacterJump {
                speed,
            } => {
                let handle = self.bodies.get(&id).ok_or(ErrorReason::InvalidEntity)?;
                let controller = runtime
                    .world
                    .components
                    .physics_character_controller(id.index() as usize)
                    .ok_or(ErrorReason::MissingComponent)?;
                require(
                    speed.is_finite()
                        && speed > 0.
                        && self.engine.bodies[*handle].body_type()
                            == RigidBodyType::KinematicPositionBased
                        && super::controller_settings::character(&controller.options)?
                            .gravity
                            .is_some(),
                )?;

                // Decide on the Host in command order, even on frames with no
                // substeps. Repeated requests cannot relaunch or buffer a jump.
                if controller.grounded && !controller.jumping {
                    self.writes.characters.push((
                        id,
                        super::controllers::CharacterMotion {
                            grounded: false,
                            vertical_speed: speed,
                            jumping: true,
                        },
                    ));
                    self.writes.apply(runtime);
                }
            }
            Operation::ResetController => {
                let drive = self
                    .pose_drives
                    .get_mut(&id)
                    .ok_or(ErrorReason::InvalidEntity)?;
                drive.reset_integrals();
            }
            Operation::ClearCouplings => {
                let h = self.multibody_handle(id)?;
                self.engine
                    .multibody_joints
                    .get_mut(h)
                    .ok_or(ErrorReason::InvalidEntity)?
                    .0
                    .clear_dof_couplings();
            }
            Operation::Surface(edit) => {
                self.edit_surface_parsed(action, edit)?;
                let pieces = &self.fragments[&id];
                return Ok((pieces.revision, pieces.handles.len() as u32));
            }
        }
        Ok(self
            .fragments
            .get(&id)
            .map_or((0, 0), |f| (f.revision, f.handles.len() as u32)))
    }

    pub(super) fn particle(
        &self,
        id: EntityId,
        particle: usize,
        local: Option<LocalParticle>,
    ) -> Result<(SoftBodyHandle, usize), ErrorReason> {
        let f = self.fragments.get(&id).ok_or(ErrorReason::InvalidEntity)?;
        if let Some(local) = local {
            require(local.revision == f.revision)?;
            let handle = self.piece(id, local.piece)?;
            require(particle < self.engine.soft_bodies[handle].num_particles())?;
            return Ok((handle, particle));
        }
        let &(h, i) = f.original.get(particle).ok_or(ErrorReason::InvalidValue)?;
        Ok((h, i as usize))
    }

    pub(super) fn piece(&self, id: EntityId, piece: usize) -> Result<SoftBodyHandle, ErrorReason> {
        self.fragments
            .get(&id)
            .ok_or(ErrorReason::InvalidEntity)?
            .handles
            .get(piece)
            .copied()
            .ok_or(ErrorReason::InvalidValue)
    }

    pub(super) fn multibody_handle(
        &self,
        id: EntityId,
    ) -> Result<MultibodyJointHandle, ErrorReason> {
        match self.joints.get(&id) {
            Some((_, _, JointHandle::Multibody(h))) => Ok(*h),
            _ => Err(ErrorReason::InvalidEntity),
        }
    }
}
