use super::{geometry, system_state::PhysicsSimulation, update::STEP};
use crate::{
    ComponentValue, EntityId, ErrorReason,
    components::{registry::ComponentStorage, schema::ComponentLifecycle},
};
use ipp_schema_derive::{SchemaComponent, SchemaDefault};
use rapier3d::{control::DynamicRayCastVehicleController, prelude::*};
use serde::Deserialize;
use std::{collections::BTreeSet, sync::Arc};

/// Held character velocity in World axes. Requires a position-kinematic body and its own collider.
#[repr(C)]
#[derive(Clone, Debug, Default, PartialEq, SchemaComponent)]
pub struct PhysicsCharacterController {
    /// Validated controller-specific tuning.
    pub options: Arc<str>,
    /// Requested World X speed.
    pub vx: f32,
    /// Requested World Y speed, including gravity if desired.
    pub vy: f32,
    /// Requested World Z speed.
    pub vz: f32,
    /// Latest Rapier ground detection output.
    pub grounded: bool,
    /// Speed along the controller's up axis from gravity and jump impulses.
    pub vertical_speed: f32,
    /// A grounded jump has launched and has not yet landed.
    pub jumping: bool,
}

impl ComponentLifecycle for PhysicsCharacterController {
    fn required_components() -> &'static [u16] {
        &[
            ComponentValue::PHYSICS_RIGID_BODY,
            ComponentValue::PHYSICS_COLLIDER,
        ]
    }

    fn validate(&self) -> Result<(), ErrorReason> {
        super::controller_settings::character(&self.options)?;
        geometry::require(self.vertical_speed.is_finite())?;

        geometry::vector([self.vx, self.vy, self.vz]).map(|_| ())
    }
}

/// Working values between substeps, published together after the final sweep.
#[derive(Default)]
pub(super) struct CharacterMotion {
    pub grounded: bool,
    pub vertical_speed: f32,
    pub jumping: bool,
}

impl From<&PhysicsCharacterController> for CharacterMotion {
    fn from(value: &PhysicsCharacterController) -> Self {
        Self {
            grounded: value.grounded,
            vertical_speed: value.vertical_speed,
            jumping: value.jumping,
        }
    }
}

/// Raycast suspension with held drive, steering and brake inputs.
#[repr(C)]
#[derive(Clone, Debug, Default, PartialEq, SchemaComponent)]
pub struct PhysicsVehicleController {
    /// Chassis axes and suspension query selection.
    pub options: Arc<str>,
    /// Chassis-local wheel layout.
    pub wheels: Arc<str>,
    /// Drive force per driven wheel.
    pub engine_force: f32,
    /// Steering angle in radians per steerable wheel.
    pub steering: f32,
    /// Maximum braking impulse per wheel.
    pub brake: f32,
    /// Number of wheels currently touching the ground.
    pub contacts: u32,
}

impl ComponentLifecycle for PhysicsVehicleController {
    fn required_components() -> &'static [u16] {
        &[ComponentValue::PHYSICS_RIGID_BODY]
    }

    fn validate(&self) -> Result<(), ErrorReason> {
        geometry::require(
            self.engine_force.is_finite()
                && self.steering.is_finite()
                && self.brake.is_finite()
                && self.brake >= 0.,
        )?;
        super::controller_settings::VehicleSettings::parse(&self.options)?;
        wheel_layout(&self.wheels).map(|_| ())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wheel {
    #[serde(default)]
    tuning: super::controller_settings::Suspension,
    direction: Option<[f32; 3]>,
    axle: Option<[f32; 3]>,
    #[serde(rename = "engineForce")]
    engine_force: Option<f32>,
    steering: Option<f32>,
    brake: Option<f32>,
    connection: [f32; 3],
    radius: f32,
    suspension: f32,
    #[serde(default)]
    steer: bool,
    #[serde(default)]
    drive: bool,
}

fn wheel_layout(text: &str) -> Result<Vec<Wheel>, ErrorReason> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let wheels: Vec<Wheel> = serde_json::from_str(text).map_err(|_| ErrorReason::InvalidValue)?;
    geometry::require(
        !wheels.is_empty()
            && wheels.len() <= 32
            && wheels.iter().all(|w| {
                w.tuning.tuning().is_ok()
                    && [w.direction, w.axle]
                        .into_iter()
                        .flatten()
                        .all(|v| geometry::vector(v).is_ok_and(|v| v.try_normalize().is_some()))
                    && [w.engine_force, w.steering, w.brake]
                        .into_iter()
                        .flatten()
                        .all(f32::is_finite)
                    && w.brake.is_none_or(|v| v >= 0.)
                    && geometry::vector(w.connection).is_ok()
                    && w.radius.is_finite()
                    && w.radius > 0.
                    && w.suspension.is_finite()
                    && w.suspension > 0.
            }),
    )?;
    Ok(wheels)
}

pub(super) struct Vehicle {
    layout: Arc<str>,
    options: Arc<str>,
    query: super::controller_settings::ControllerQuery,
    wheels: Vec<Wheel>,
    pub(super) controller: DynamicRayCastVehicleController,
}

impl Vehicle {
    fn new(body: RigidBodyHandle, declaration: &PhysicsVehicleController) -> Self {
        let mut controller = DynamicRayCastVehicleController::new(body);
        let layout = &declaration.wheels;
        let settings = super::controller_settings::VehicleSettings::parse(&declaration.options)
            .expect("validated vehicle settings");
        controller.index_up_axis = settings.up_axis.unwrap_or(1);
        controller.index_forward_axis = settings.forward_axis.unwrap_or(2);
        let wheels = wheel_layout(layout).expect("validated wheel layout");
        for w in &wheels {
            controller.add_wheel(
                Vector::from_array(w.connection),
                w.direction
                    .map(Vector::from_array)
                    .unwrap_or(-Vector::Y)
                    .normalize(),
                w.axle
                    .map(Vector::from_array)
                    .unwrap_or(-Vector::X)
                    .normalize(),
                w.suspension,
                w.radius,
                &w.tuning.tuning().expect("validated tuning"),
            );
        }
        Self {
            layout: layout.clone(),
            options: declaration.options.clone(),
            query: settings.query,
            wheels,
            controller,
        }
    }
}

impl PhysicsSimulation {
    pub(super) fn drive_controllers(
        &mut self,
        vehicles: &BTreeSet<EntityId>,
        publish: bool,
        storage: &ComponentStorage,
    ) {
        let dt = STEP as f32;
        let world = &mut self.engine;
        for (id, motion) in &mut self.writes.characters {
            let id = *id;
            let d = storage
                .physics_character_controller(id.index() as usize)
                .unwrap();

            if let Some(&(Some(body), collider)) = self.colliders.get(&id)
                && self.bodies.get(&id) == Some(&body)
                && world.bodies[body].body_type() == RigidBodyType::KinematicPositionBased
            {
                let shape = &world.colliders[collider];
                let drive = self.character_drives.entry(id).or_insert_with(|| {
                    super::controller_settings::character(&d.options).expect("validated controller")
                });
                let up = drive.controller.up;
                let mut velocity = Vector::new(d.vx, d.vy, d.vz);
                if let Some(gravity) = drive.gravity {
                    // Integrate the displacement at the midpoint of this fixed interval.
                    // Ground contact clears accumulated fall speed, never the held input.
                    let delta = gravity * dt;
                    velocity += up * (motion.vertical_speed - 0.5 * delta);
                    motion.vertical_speed -= delta;
                } else {
                    motion.vertical_speed = 0.;
                    motion.jumping = false;
                }

                let mut ceiling = false;
                let queries = world.query_pipeline_with_filter(drive.query.filter(body));
                let mut hits = Vec::new();
                let movement = drive.controller.move_shape(
                    dt,
                    &queries,
                    shape.shape(),
                    shape.position(),
                    velocity * dt,
                    |hit| {
                        ceiling |= hit.hit.normal1.dot(up) < -1.0e-3;
                        if drive.push_mass.is_some() || drive.report_hits {
                            hits.push(hit);
                        }
                    },
                );

                if ceiling && motion.vertical_speed > 0. {
                    motion.vertical_speed = 0.;
                }

                motion.grounded = movement.grounded && motion.vertical_speed <= 0.;
                if motion.grounded {
                    motion.vertical_speed = 0.;
                    motion.jumping = false;
                }

                if publish && drive.report_hits {
                    let reports:Vec<_>=hits.iter().take(128).map(|h|serde_json::json!({"collider":super::system_state::collider_owner(world,&world.colliders[h.handle]).expect("World-owned collider").to_bits().to_string(),"normal":h.hit.normal1.to_array(),"point":h.hit.witness1.to_array(),"applied":h.translation_applied.to_array(),"remaining":h.translation_remaining.to_array()})).collect();
                    self.character_reports.insert(
                        id,
                        serde_json::json!({
                            "grounded": motion.grounded,
                            "verticalSpeed": motion.vertical_speed,
                            "jumping": motion.jumping,
                            "sliding": movement.is_sliding_down_slope,
                            "translation": movement.translation.to_array(),
                            "hitCount": hits.len(),
                            "hits": reports,
                        }),
                    );
                }
                if let Some(mass) = drive.push_mass {
                    let shape = world.colliders[collider].shared_shape().clone();
                    let mut queries = world.broad_phase.as_query_pipeline_mut(
                        world.narrow_phase.query_dispatcher(),
                        &mut world.bodies,
                        &mut world.colliders,
                        drive.query.filter(body),
                    );
                    drive.controller.solve_character_collision_impulses(
                        dt,
                        &mut queries,
                        shape.as_ref(),
                        mass,
                        &hits,
                    );
                }

                let target = world.bodies[body].next_position().translation + movement.translation;
                world.bodies[body].set_next_kinematic_translation(target);
            } else {
                *motion = CharacterMotion::default();
            }
        }

        for &id in vehicles {
            let d = storage
                .physics_vehicle_controller(id.index() as usize)
                .unwrap();
            let mut contacts = 0;
            if let Some(&body) = self.bodies.get(&id)
                && world.bodies[body].is_dynamic()
                && !d.wheels.is_empty()
            {
                let vehicle = self
                    .vehicles
                    .entry(id)
                    .or_insert_with(|| Vehicle::new(body, d));
                if vehicle.layout != d.wheels || vehicle.options != d.options {
                    *vehicle = Vehicle::new(body, d);
                }
                for (wheel, settings) in vehicle
                    .controller
                    .wheels_mut()
                    .iter_mut()
                    .zip(&vehicle.wheels)
                {
                    wheel.engine_force = settings.engine_force.unwrap_or(if settings.drive {
                        d.engine_force
                    } else {
                        0.
                    });
                    wheel.steering = settings.steering.unwrap_or(if settings.steer {
                        d.steering
                    } else {
                        0.
                    });
                    wheel.brake = settings.brake.unwrap_or(d.brake);
                }
                let queries = world.broad_phase.as_query_pipeline_mut(
                    world.narrow_phase.query_dispatcher(),
                    &mut world.bodies,
                    &mut world.colliders,
                    vehicle.query.filter(body),
                );
                vehicle.controller.update_vehicle(dt, queries);
                contacts = vehicle
                    .controller
                    .wheels()
                    .iter()
                    .filter(|w| w.raycast_info().is_in_contact)
                    .count() as u32;
            }
            if publish {
                self.writes.vehicle(id, d.contacts, contacts);
            }
        }
    }
}

/// Retained position and orientation target for a dynamic body.
#[repr(C)]
#[derive(Clone, Debug, PartialEq, SchemaComponent, SchemaDefault)]
pub struct PhysicsPoseController {
    /// Validated controller-specific tuning.
    pub options: Arc<str>,
    /// World-space target X.
    pub x: f32,
    /// World-space target Y.
    pub y: f32,
    /// World-space target Z.
    pub z: f32,
    /// Target unit quaternion X.
    pub qx: f32,
    /// Target unit quaternion Y.
    pub qy: f32,
    /// Target unit quaternion Z.
    pub qz: f32,
    /// Target unit quaternion W.
    #[default_value(1.0)]
    pub qw: f32,
    /// Proportional gain.
    #[default_value(20.)]
    pub kp: f32,
    /// Integral gain (zero for PD).
    pub ki: f32,
    /// Derivative gain.
    #[default_value(1.0)]
    pub kd: f32,
}

impl ComponentLifecycle for PhysicsPoseController {
    fn required_components() -> &'static [u16] {
        &[ComponentValue::PHYSICS_RIGID_BODY]
    }

    fn validate(&self) -> Result<(), ErrorReason> {
        super::body_settings::options::<super::controller_settings::PoseSettings>(&self.options)?
            .drive(self.kp, self.ki, self.kd)?;
        geometry::pose(
            [self.x, self.y, self.z],
            [self.qx, self.qy, self.qz, self.qw],
        )?;
        geometry::require(
            [self.kp, self.ki, self.kd]
                .iter()
                .all(|v| v.is_finite() && *v >= 0.),
        )
    }
}

pub(super) struct PoseDrive {
    gains: [f32; 3],
    options: Arc<str>,
    controller: rapier3d::control::PidController,
    velocity: RigidBodyVelocity<f32>,
}

impl PoseDrive {
    pub(super) fn reset_integrals(&mut self) {
        self.controller.reset_integrals();
    }
}

impl PhysicsSimulation {
    pub(super) fn drive_poses(&mut self, poses: &BTreeSet<EntityId>, storage: &ComponentStorage) {
        for &id in poses {
            let Some(&handle) = self.bodies.get(&id) else {
                continue;
            };
            let body = &mut self.engine.bodies[handle];
            if !body.is_dynamic() {
                self.pose_drives.remove(&id);
                continue;
            }
            let d = storage
                .physics_pose_controller(id.index() as usize)
                .unwrap();
            let gains = [d.kp, d.ki, d.kd];
            let make = || {
                super::body_settings::options::<super::controller_settings::PoseSettings>(
                    &d.options,
                )
                .expect("validated options")
                .drive(d.kp, d.ki, d.kd)
                .expect("validated drive")
            };
            let create = || {
                let (controller, velocity) = make();
                PoseDrive {
                    gains,
                    options: d.options.clone(),
                    controller,
                    velocity,
                }
            };
            let drive = self.pose_drives.entry(id).or_insert_with(create);
            if drive.gains != gains
                || (!Arc::ptr_eq(&drive.options, &d.options) && drive.options != d.options)
            {
                *drive = create();
            }
            let controller = &mut drive.controller;
            let velocity = drive.velocity;
            let target = geometry::pose([d.x, d.y, d.z], [d.qx, d.qy, d.qz, d.qw])
                .expect("validated pose target");
            let correction = controller.rigid_body_correction(STEP as f32, body, target, velocity);
            let linear = body.linvel() + correction.linvel;
            let angular = body.angvel() + correction.angvel;
            if linear.is_finite() && angular.is_finite() {
                body.set_linvel(linear, true);
                body.set_angvel(angular, true);
            }
        }
    }
}
