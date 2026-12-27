//! Bounded solver reads sampled after evaluation. Identifiers cross JSON as decimal strings.
use super::{
    PhysicsSystem,
    actions::{V, entity},
    geometry::{pose, require},
    system_state::{JointHandle, PhysicsSimulation},
};
use crate::ErrorReason;
use rapier3d::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::fmt::{self, Write};

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Read {
    World,
    Collider {
        target: String,
        mesh: Option<MeshSelection>,
    },
    Body {
        target: String,
        point: Option<V>,
    },
    Joint {
        target: String,
    },
    ForwardKinematics {
        target: String,
        displacements: Option<Vec<f32>>,
    },
    InverseKinematics {
        target: String,
        position: V,
        #[serde(default = "super::geometry::identity")]
        rotation: [f32; 4],
        iterations: Option<usize>,
        damping: Option<f32>,
        linear_tolerance: Option<f32>,
        angular_tolerance: Option<f32>,
        movable_links: Option<Vec<String>>,
        axes: Option<u8>,
    },
    Contacts {
        target: String,
        other: String,
        target_mesh: Option<MeshSelection>,
        other_mesh: Option<MeshSelection>,
    },
    Wheels {
        target: String,
    },
    Character {
        target: String,
    },
    Soft {
        target: String,
        #[serde(default)]
        piece: usize,
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
        elements: Elements,
    },
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct MeshSelection {
    piece: usize,
    cluster: u32,
    mesh: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Elements {
    Particles,
    Edges,
    Cells,
    Dihedrals,
    Faces,
    Clusters,
    Attachments,
}

/// Bound the encoded reply while streaming each observation into its final buffer.
struct Reply {
    json: String,
    limit: usize,
}

impl Write for Reply {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if text.len() > self.limit.saturating_sub(self.json.len()) {
            return Err(fmt::Error);
        }

        self.json.push_str(text);
        Ok(())
    }
}

impl PhysicsSystem {
    /// Read all selections at the same completed tick, preserving their order.
    pub fn read_batch(&self, spec: &str, max_bytes: usize) -> Result<String, ErrorReason> {
        let reads: Vec<Read> = serde_json::from_str(spec).map_err(|_| ErrorReason::InvalidValue)?;
        require(!reads.is_empty() && reads.len() <= super::MAX_PHYSICS_QUERIES)?;
        let mut reply = Reply {
            json: String::new(),
            limit: max_bytes,
        };
        let mut separator = '[';

        for read in reads {
            let value = if matches!(read, Read::World) {
                let defaults;
                let world = if let Some(sim) = &self.simulation {
                    &sim.engine
                } else {
                    let mut empty = PhysicsWorld::default();
                    self.settings.apply(&mut empty)?;
                    defaults = empty;
                    &defaults
                };
                json!({"gravity":world.gravity.to_array(),"solverIterations":world.integration_parameters.num_solver_iterations,"stepSeconds":super::update::STEP,"settings":self.settings})
            } else {
                self.simulation
                    .as_ref()
                    .ok_or(ErrorReason::InvalidEntity)?
                    .observe(read)?
            };
            write!(reply, "{separator}{value}").map_err(|_| ErrorReason::Capacity)?;
            separator = ',';
        }

        reply.write_char(']').map_err(|_| ErrorReason::Capacity)?;
        Ok(reply.json)
    }
}

impl PhysicsSimulation {
    fn contact_handle(
        &self,
        target: &str,
        selection: Option<MeshSelection>,
    ) -> Result<ColliderHandle, ErrorReason> {
        let id = entity(target)?;
        if selection.is_none()
            && let Some((_, h)) = self.colliders.get(&id)
        {
            return Ok(*h);
        }
        let s = selection.unwrap_or_default();
        self.engine.soft_bodies[self.piece(id, s.piece)?]
            .mesh(SoftMeshId {
                cluster: s.cluster,
                mesh: s.mesh,
            })
            .map(|mesh| mesh.collider())
            .ok_or(ErrorReason::InvalidValue)
    }

    fn observe(&self, read: Read) -> Result<Value, ErrorReason> {
        let world = &self.engine;
        Ok(match read {
            Read::World => unreachable!(),
            Read::Collider {
                target,
                mesh,
            } => {
                let collider = &world.colliders[self.contact_handle(&target, mesh)?];
                let aabb = collider.compute_aabb();
                let groups = collider.collision_groups();
                let solver = collider.solver_groups();
                let pose = collider.position();
                let parent = collider
                    .parent()
                    .and_then(|handle| world.bodies.get(handle));
                json!({
                    "position":pose.translation.to_array(), "rotation":pose.rotation.to_array(),
                    "body":parent.map(|body|body.user_data.to_string()),
                    "min":aabb.mins.to_array(), "max":aabb.maxs.to_array(),
                    "membership":groups.memberships.bits(), "filter":groups.filter.bits(),
                    "solverMembership":solver.memberships.bits(), "solverFilter":solver.filter.bits(),
                    "mass":collider.mass(), "volume":collider.volume(),
                    "friction":collider.friction(), "restitution":collider.restitution(),
                    "sensor":collider.is_sensor(), "enabled":collider.is_enabled(), "contactSkin":collider.contact_skin()
                })
            }
            Read::Body {
                point,
                target,
            } => {
                let h = self
                    .bodies
                    .get(&entity(&target)?)
                    .ok_or(ErrorReason::InvalidEntity)?;
                let b = &world.bodies[*h];
                let at_point = point
                    .map(super::geometry::vector)
                    .transpose()?
                    .map(|p| b.velocity_at_point(p).to_array());
                json!({
                    "position":b.translation().to_array(), "rotation":b.rotation().to_array(),
                    "velocity":b.linvel().to_array(), "angularVelocity":b.angvel().to_array(),
                    "mass":b.mass(),"centerOfMass":b.center_of_mass().to_array(),
                    "effectiveInverseMass":b.mass_properties().effective_inv_mass.to_array(),
                    "kineticEnergy":b.kinetic_energy(),"velocityAtPoint":at_point,
                    "force":b.user_force().to_array(), "torque":b.user_torque().to_array(),
                    "sleeping":b.is_sleeping(), "enabled":b.is_enabled(), "lockedAxes":b.locked_axes().bits()
                })
            }
            Read::Joint {
                target,
            } => {
                let (_, _, j) = self
                    .joints
                    .get(&entity(&target)?)
                    .ok_or(ErrorReason::InvalidEntity)?;
                match j {
                    JointHandle::Impulse(h) => {
                        let j = world
                            .impulse_joints
                            .get(*h)
                            .ok_or(ErrorReason::InvalidEntity)?;
                        json!({"multibody":false,"impulses":j.impulses.as_slice(),"limitImpulses":j.data.limits.map(|l|l.impulse),"motorImpulses":j.data.motors.map(|m|m.impulse)})
                    }
                    JointHandle::Multibody(h) => {
                        let (m, i) = world
                            .multibody_joints
                            .get(*h)
                            .ok_or(ErrorReason::InvalidEntity)?;
                        json!({"multibody":true,"link":i,"dofs":m.ndofs(),"velocity":m.generalized_velocity().as_slice(),"acceleration":m.generalized_acceleration().as_slice(),"couplings":m.couplings().len()})
                    }
                }
            }
            Read::ForwardKinematics {
                target,
                displacements,
            } => {
                let h = self.multibody_handle(entity(&target)?)?;
                let (m, i) = world
                    .multibody_joints
                    .get(h)
                    .ok_or(ErrorReason::InvalidEntity)?;
                require(
                    displacements
                        .as_ref()
                        .is_none_or(|d| d.len() == m.ndofs() && d.iter().all(|v| v.is_finite())),
                )?;
                let p = m.forward_kinematics_single_link(
                    &world.bodies,
                    i,
                    displacements.as_deref(),
                    None,
                );
                json!({"position":p.translation.to_array(),"rotation":p.rotation.to_array()})
            }
            Read::InverseKinematics {
                target,
                position,
                rotation,
                iterations,
                damping,
                linear_tolerance,
                angular_tolerance,
                movable_links,
                axes,
            } => {
                let h = self.multibody_handle(entity(&target)?)?;
                let (m, i) = world
                    .multibody_joints
                    .get(h)
                    .ok_or(ErrorReason::InvalidEntity)?;
                let mut options = InverseKinematicsOption::default();
                if let Some(v) = iterations {
                    require((1..=256).contains(&v))?;
                    options.max_iters = v;
                }
                if let Some(v) = damping {
                    require(v.is_finite() && v > 0.)?;
                    options.damping = v;
                }
                if let Some(v) = axes {
                    options.constrained_axes =
                        JointAxesMask::from_bits(v).ok_or(ErrorReason::InvalidValue)?;
                }
                if let Some(v) = linear_tolerance {
                    require(v.is_finite() && v >= 0.)?;
                    options.epsilon_linear = v;
                }
                if let Some(v) = angular_tolerance {
                    require(v.is_finite() && v >= 0.)?;
                    options.epsilon_angular = v;
                }
                let links = movable_links
                    .map(|ids| {
                        ids.iter()
                            .map(|id| entity(id))
                            .collect::<Result<std::collections::BTreeSet<_>, _>>()
                    })
                    .transpose()?;
                let mut delta = rapier3d::na::DVector::zeros(m.ndofs());
                m.inverse_kinematics(
                    &world.bodies,
                    i,
                    &options,
                    &pose(position, rotation)?,
                    |link| {
                        links.as_ref().is_none_or(|ids| {
                            ids.contains(&crate::EntityId::from_bits(
                                world.bodies[link.rigid_body_handle()].user_data as u64,
                            ))
                        })
                    },
                    &mut delta,
                );
                require(delta.iter().all(|v| v.is_finite()))?;
                json!(delta.as_slice())
            }
            Read::Contacts {
                target,
                other,
                target_mesh,
                other_mesh,
            } => {
                let (a, b) = (
                    self.contact_handle(&target, target_mesh)?,
                    self.contact_handle(&other, other_mesh)?,
                );
                let pair = world.contact_pair(a, b);
                let mut manifolds = Vec::new();
                let mut count = 0;
                for m in pair.into_iter().flat_map(|p| p.manifolds()) {
                    count += 1 + m.points.len() + m.data.solver_contacts.len();
                    if count > 256 {
                        return Err(ErrorReason::Capacity);
                    }
                    let points:Vec<_>=m.points.iter().map(|c|json!({"local1":c.local_p1.to_array(),"local2":c.local_p2.to_array(),"distance":c.dist,"impulse":c.data.impulse,"tangentImpulse":c.data.tangent_impulse.as_slice()})).collect();
                    let solver:Vec<_>=m.data.solver_contacts.iter().map(|c|{
                        let (a,b)=m.data.solver_contact_world_points(c,&world.bodies);
                        json!({"point1":a.to_array(),"point2":b.to_array(),"distance":c.dist,"tangentVelocity":c.tangent_velocity.to_array()})
                    }).collect();
                    manifolds.push(json!({"normal":m.data.normal.to_array(),"localNormal1":m.local_n1.to_array(),"localNormal2":m.local_n2.to_array(),"friction":m.data.friction,"restitution":m.data.restitution,"solver":solver,"points":points,"subshape1":m.subshape1,"subshape2":m.subshape2}));
                }
                let mut soft_impulses = Vec::new();
                if let Some(pair) = pair
                    && let Some(contacts) = pair.soft()
                {
                    for slot in contacts.impulses(pair.collider1) {
                        if count + soft_impulses.len() >= 256 {
                            return Err(ErrorReason::Capacity);
                        }
                        soft_impulses.push(json!({
                            "normal": slot.normal.to_array(),
                            "impulse": slot.impulse,
                            "tangentImpulse": slot.tangent_impulse.to_array()
                        }));
                    }
                }
                json!({"intersecting":world.intersection_pair(a,b).unwrap_or(false),"reversed":pair.is_some_and(|p|p.collider1!=a),"impulse":pair.map_or(Vector::ZERO,|p|p.total_impulse()).to_array(),"manifolds":manifolds,"softImpulses":soft_impulses})
            }
            Read::Wheels {
                target,
            } => {
                let v = self
                    .vehicles
                    .get(&entity(&target)?)
                    .ok_or(ErrorReason::InvalidEntity)?;
                let wheels:Vec<_>=v.controller.wheels().iter().map(|w|{
                    let ray=w.raycast_info();
                    json!({"groundObject":ray.ground_object.and_then(|h| world.colliders.get(h)).and_then(|c|super::system_state::collider_owner(world,c)).map(|id|id.to_bits().to_string()),"center":w.center().to_array(),"axle":w.axle().to_array(),"suspension":w.suspension().to_array(),"grounded":ray.is_in_contact,"point":ray.contact_point_ws.to_array(),"normal":ray.contact_normal_ws.to_array(),"suspensionLength":ray.suspension_length,"suspensionForce":w.wheel_suspension_force,"rotation":w.rotation,"forwardImpulse":w.forward_impulse,"sideImpulse":w.side_impulse})
                }).collect();
                json!({"upAxis":v.controller.index_up_axis,"forwardAxis":v.controller.index_forward_axis,"speed":v.controller.current_vehicle_speed,"wheels":wheels})
            }
            Read::Character {
                target,
            } => self
                .character_reports
                .get(&entity(&target)?)
                .cloned()
                .ok_or(ErrorReason::InvalidEntity)?,
            Read::Soft {
                target,
                piece,
                offset,
                limit,
                elements,
            } => {
                let id = entity(&target)?;
                let b = &world.soft_bodies[self.piece(id, piece)?];
                let limit = limit.unwrap_or(32);
                require((1..=128).contains(&limit))?;
                macro_rules! page {
                    ($slice:expr,$convert:expr) => {{
                        let values = $slice;
                        require(offset <= values.len())?;
                        (
                            values.len(),
                            values
                                .iter()
                                .skip(offset)
                                .take(limit)
                                .map($convert)
                                .collect::<Vec<_>>(),
                        )
                    }};
                }
                let (total, items) = match elements {
                    Elements::Particles => page!(
                        b.particles(),
                        |p| json!({"position":p.position().to_array(),"velocity":p.velocity().to_array(),"mass":p.mass(),"pinned":p.is_pinned(),"damaged":p.is_damaged(),"force":p.force().to_array()})
                    ),
                    Elements::Edges => page!(
                        b.edges(),
                        |e| json!({"vertices":e.vertices,"stress":e.stress(),"impulse":e.impulse(),"plasticStrain":e.plastic_strain(),"restLength":e.rest_length})
                    ),
                    Elements::Cells => page!(
                        b.cells(),
                        |e| json!({"vertices":e.vertices,"stress":e.stress(),"plasticStretch":e.plastic_stretch().to_cols_array(),"restVolume":e.rest_volume})
                    ),
                    Elements::Dihedrals => page!(
                        b.dihedrals(),
                        |e| json!({"vertices":e.vertices,"plasticSet":e.plastic_set(),"restAngle":e.rest_angle})
                    ),
                    Elements::Faces => page!(b.boundary(), |e| json!(e)),
                    Elements::Clusters => page!(
                        b.clusters(),
                        |c| json!({"live":c.is_live(),"particles":c.particles().len(),"shapeMatching":c.shape_matching_enabled()})
                    ),
                    Elements::Attachments => page!(
                        b.particle_attachments(),
                        |a| json!({"particle":a.particle,"body":world.bodies[a.body].user_data.to_string(),"anchor":a.local_anchor.to_array()})
                    ),
                };
                json!({"revision":self.fragments[&id].revision,"total":total,"offset":offset,"items":items})
            }
        })
    }
}
