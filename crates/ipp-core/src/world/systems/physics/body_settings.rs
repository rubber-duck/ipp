use super::geometry::{pose, require, vector};
use crate::ErrorReason;
use rapier3d::prelude::*;
use serde::{Deserialize, de::DeserializeOwned};

pub(super) fn options<T: Default + DeserializeOwned>(s: &str) -> Result<T, ErrorReason> {
    if s.is_empty() {
        Ok(T::default())
    } else {
        serde_json::from_str(s).map_err(|_| ErrorReason::InvalidValue)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Inertia {
    mass: f32,
    center: [f32; 3],
    principal: [f32; 3],
    #[serde(default = "super::geometry::identity")]
    rotation: [f32; 4],
}

impl Inertia {
    fn properties(&self) -> Result<MassProperties, ErrorReason> {
        let frame = pose(self.center, self.rotation)?;
        let principal = vector(self.principal)?;
        require(self.mass.is_finite() && self.mass >= 0. && principal.min_element() >= 0.)?;
        Ok(MassProperties::with_principal_inertia_frame(
            frame.translation,
            self.mass,
            principal,
            frame.rotation,
        ))
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub(super) struct BodySettings {
    locked_axes: u8,
    mass: Option<f32>,
    inertia: Option<Inertia>,
    enabled: Option<bool>,
    dominance: i8,
    solver_iterations: usize,
    pgs_iterations: usize,
    soft_ccd_prediction: f32,
    gyroscopic_forces: bool,
    allow_fast_rotation: bool,
    can_sleep: Option<bool>,
    sleep_linear_threshold: Option<f32>,
    sleep_angular_threshold: Option<f32>,
    sleep_time: Option<f32>,
}

impl BodySettings {
    pub fn validate(&self) -> Result<(), ErrorReason> {
        require(
            LockedAxes::from_bits(self.locked_axes).is_some()
                && self.solver_iterations <= 256
                && self.pgs_iterations <= 256
                && self.soft_ccd_prediction.is_finite()
                && self.soft_ccd_prediction >= 0.
                && (self.mass.is_none() || self.inertia.is_none())
                && [
                    self.mass,
                    self.sleep_linear_threshold,
                    self.sleep_angular_threshold,
                    self.sleep_time,
                ]
                .into_iter()
                .flatten()
                .all(|v| v.is_finite() && v >= 0.),
        )?;
        if let Some(i) = &self.inertia {
            i.properties()?;
        }
        Ok(())
    }

    pub fn apply(&self, body: &mut RigidBody) {
        body.set_locked_axes(LockedAxes::from_bits_retain(self.locked_axes), true);
        body.set_enabled(self.enabled.unwrap_or(true));
        if let Some(i) = &self.inertia {
            body.set_additional_mass_properties(i.properties().expect("validated inertia"), true);
        } else {
            body.set_additional_mass(self.mass.unwrap_or(0.), true);
        }
        body.set_dominance_group(self.dominance);
        body.set_additional_solver_iterations(self.solver_iterations);
        body.set_additional_pgs_iterations(self.pgs_iterations);
        body.set_soft_ccd_prediction(self.soft_ccd_prediction);
        body.enable_gyroscopic_forces(self.gyroscopic_forces);
        body.set_allow_fast_rotation(self.allow_fast_rotation);
        let activation = body.activation_mut();
        let defaults = RigidBodyActivation::default();
        let sleep = self.can_sleep.unwrap_or(true);
        activation.normalized_linear_threshold = if sleep {
            self.sleep_linear_threshold
                .unwrap_or(defaults.normalized_linear_threshold)
        } else {
            -1.
        };
        activation.angular_threshold = if sleep {
            self.sleep_angular_threshold
                .unwrap_or(defaults.angular_threshold)
        } else {
            -1.
        };
        activation.time_until_sleep = self.sleep_time.unwrap_or(defaults.time_until_sleep);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Combine {
    Average,
    Min,
    Multiply,
    Max,
}

impl From<Combine> for CoefficientCombineRule {
    fn from(rule: Combine) -> Self {
        match rule {
            Combine::Average => Self::Average,
            Combine::Min => Self::Min,
            Combine::Multiply => Self::Multiply,
            Combine::Max => Self::Max,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ColliderSettings {
    contact_skin: Option<f32>,
    solver_membership: Option<u32>,
    solver_filter: Option<u32>,
    groups_or: bool,
    solver_groups_or: bool,
    friction_combine: Option<Combine>,
    restitution_combine: Option<Combine>,
    collision_types: Option<u16>,
    enabled: Option<bool>,
    mass: Option<f32>,
    inertia: Option<Inertia>,
}

impl ColliderSettings {
    pub fn apply(
        self,
        mut c: ColliderBuilder,
        membership: u32,
        filter: u32,
    ) -> Result<ColliderBuilder, ErrorReason> {
        require(
            !(self.mass.is_some() && self.inertia.is_some())
                && [self.contact_skin, self.mass]
                    .into_iter()
                    .flatten()
                    .all(|v| v.is_finite() && v >= 0.),
        )?;
        let groups = |m, f, or| {
            InteractionGroups::new(
                Group::from_bits_retain(m),
                Group::from_bits_retain(f),
                if or {
                    InteractionTestMode::Or
                } else {
                    InteractionTestMode::And
                },
            )
        };
        c = c
            .collision_groups(groups(membership, filter, self.groups_or))
            .solver_groups(groups(
                self.solver_membership.unwrap_or(u32::MAX),
                self.solver_filter.unwrap_or(u32::MAX),
                self.solver_groups_or,
            ));
        if let Some(v) = self.mass {
            c = c.mass(v);
        }
        if let Some(v) = self.inertia {
            c = c.mass_properties(v.properties()?);
        }
        if let Some(v) = self.collision_types {
            c = c.active_collision_types(
                ActiveCollisionTypes::from_bits(v).ok_or(ErrorReason::InvalidValue)?,
            );
        }
        if let Some(v) = self.friction_combine {
            c = c.friction_combine_rule(v.into());
        }
        if let Some(v) = self.restitution_combine {
            c = c.restitution_combine_rule(v.into());
        }
        Ok(c.enabled(self.enabled.unwrap_or(true))
            .contact_skin(self.contact_skin.unwrap_or(0.)))
    }
}
