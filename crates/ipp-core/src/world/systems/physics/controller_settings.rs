use super::{
    actions::V,
    body_settings::options,
    geometry::{require, vector},
};
use crate::ErrorReason;
use rapier3d::{
    control::{
        CharacterAutostep, CharacterLength, KinematicCharacterController, PidController,
        WheelTuning,
    },
    prelude::*,
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(untagged)]
enum Length {
    Absolute(f32),
    Relative {
        relative: f32,
    },
}

impl Length {
    fn value(&self) -> Result<CharacterLength, ErrorReason> {
        let v = match self {
            Self::Absolute(v)
            | Self::Relative {
                relative: v,
            } => *v,
        };
        require(v.is_finite() && v >= 0.)?;
        Ok(match self {
            Self::Absolute(_) => CharacterLength::Absolute(v),
            Self::Relative {
                ..
            } => CharacterLength::Relative(v),
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Autostep {
    max_height: Length,
    min_width: Length,
    #[serde(default)]
    include_dynamic_bodies: bool,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct CharacterSettings {
    query: ControllerQuery,
    up: Option<V>,
    gravity: Option<f32>,
    offset: Option<Length>,
    slide: Option<bool>,
    autostep: Option<Autostep>,
    max_slope_climb_angle: Option<f32>,
    min_slope_slide_angle: Option<f32>,
    snap_to_ground: Option<Length>,
    disable_snap: bool,
    normal_nudge_factor: Option<f32>,
    push_mass: Option<f32>,
    report_hits: bool,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ControllerQuery {
    membership: Option<u32>,
    filter: Option<u32>,
    include_sensors: bool,
    exclude_dynamic: bool,
    exclude_fixed: bool,
    exclude_kinematic: bool,
}

impl ControllerQuery {
    pub(super) fn filter(&self, body: RigidBodyHandle) -> QueryFilter<'static> {
        let mut query =
            QueryFilter::default()
                .exclude_rigid_body(body)
                .groups(InteractionGroups::new(
                    Group::from_bits_retain(self.membership.unwrap_or(u32::MAX)),
                    Group::from_bits_retain(self.filter.unwrap_or(u32::MAX)),
                    InteractionTestMode::And,
                ));
        if !self.include_sensors {
            query = query.exclude_sensors();
        }
        if self.exclude_dynamic {
            query.flags |= QueryFilterFlags::EXCLUDE_DYNAMIC;
        }
        if self.exclude_fixed {
            query.flags |= QueryFilterFlags::EXCLUDE_FIXED;
        }
        if self.exclude_kinematic {
            query.flags |= QueryFilterFlags::EXCLUDE_KINEMATIC;
        }
        query
    }
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct VehicleSettings {
    pub up_axis: Option<usize>,
    pub forward_axis: Option<usize>,
    pub query: ControllerQuery,
}

impl VehicleSettings {
    pub(super) fn parse(text: &str) -> Result<Self, ErrorReason> {
        let settings: Self = options(text)?;
        let (up, forward) = (
            settings.up_axis.unwrap_or(1),
            settings.forward_axis.unwrap_or(2),
        );
        require(up < 3 && forward < 3 && up != forward)?;
        Ok(settings)
    }
}

pub(super) struct CharacterDrive {
    pub query: ControllerQuery,
    pub controller: KinematicCharacterController,
    pub gravity: Option<f32>,
    pub push_mass: Option<f32>,
    pub report_hits: bool,
}

pub(super) fn character(s: &str) -> Result<CharacterDrive, ErrorReason> {
    let d: CharacterSettings = options(s)?;
    let mut c = KinematicCharacterController::default();
    require(
        [d.max_slope_climb_angle, d.min_slope_slide_angle]
            .into_iter()
            .flatten()
            .all(|a| (0.0..=std::f32::consts::FRAC_PI_2).contains(&a)),
    )?;
    require(
        [d.normal_nudge_factor, d.push_mass, d.gravity]
            .into_iter()
            .flatten()
            .all(|v| v.is_finite() && v > 0.),
    )?;
    if let Some(up) = d.up {
        c.up = vector(up)?
            .try_normalize()
            .ok_or(ErrorReason::InvalidValue)?;
    }
    if let Some(l) = d.offset {
        c.offset = l.value()?;
    }
    if let Some(v) = d.slide {
        c.slide = v;
    }
    if let Some(a) = d.autostep {
        c.autostep = Some(CharacterAutostep {
            max_height: a.max_height.value()?,
            min_width: a.min_width.value()?,
            include_dynamic_bodies: a.include_dynamic_bodies,
        });
    }
    if let Some(v) = d.max_slope_climb_angle {
        c.max_slope_climb_angle = v;
    }
    if let Some(v) = d.min_slope_slide_angle {
        c.min_slope_slide_angle = v;
    }
    if let Some(v) = d.normal_nudge_factor {
        c.normal_nudge_factor = v;
    }
    if let Some(l) = d.snap_to_ground {
        c.snap_to_ground = Some(l.value()?);
    }
    if d.disable_snap {
        c.snap_to_ground = None;
    }
    Ok(CharacterDrive {
        query: d.query,
        controller: c,
        gravity: d.gravity,
        push_mass: d.push_mass,
        report_hits: d.report_hits,
    })
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub(super) struct Suspension {
    stiffness: Option<f32>,
    compression: Option<f32>,
    damping: Option<f32>,
    max_travel: Option<f32>,
    side_friction: Option<f32>,
    friction_slip: Option<f32>,
    max_force: Option<f32>,
}

impl Suspension {
    pub fn tuning(&self) -> Result<WheelTuning, ErrorReason> {
        let mut w = WheelTuning::default();
        for (v, out) in [
            (self.stiffness, &mut w.suspension_stiffness),
            (self.compression, &mut w.suspension_compression),
            (self.damping, &mut w.suspension_damping),
            (self.max_travel, &mut w.max_suspension_travel),
            (self.side_friction, &mut w.side_friction_stiffness),
            (self.friction_slip, &mut w.friction_slip),
            (self.max_force, &mut w.max_suspension_force),
        ] {
            if let Some(value) = v {
                require(value.is_finite() && value >= 0.)?;
                *out = value;
            }
        }
        Ok(w)
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub(super) struct PoseSettings {
    axes: Option<u8>,
    linear_kp: Option<V>,
    linear_ki: Option<V>,
    linear_kd: Option<V>,
    angular_kp: Option<V>,
    angular_ki: Option<V>,
    angular_kd: Option<V>,
    velocity: Option<V>,
    angular_velocity: Option<V>,
}

impl PoseSettings {
    pub fn drive(
        &self,
        kp: f32,
        ki: f32,
        kd: f32,
    ) -> Result<(PidController, RigidBodyVelocity<f32>), ErrorReason> {
        let axes = AxesMask::from_bits(self.axes.unwrap_or(AxesMask::all().bits()))
            .ok_or(ErrorReason::InvalidValue)?;
        let mut c = PidController::new(kp, ki, kd, axes);
        for (v, out) in [
            (self.linear_kp, &mut c.pd.lin_kp),
            (self.linear_ki, &mut c.lin_ki),
            (self.linear_kd, &mut c.pd.lin_kd),
            (self.angular_kp, &mut c.pd.ang_kp),
            (self.angular_ki, &mut c.ang_ki),
            (self.angular_kd, &mut c.pd.ang_kd),
        ] {
            if let Some(v) = v {
                let v = vector(v)?;
                require(v.min_element() >= 0.)?;
                *out = v;
            }
        }
        Ok((
            c,
            RigidBodyVelocity {
                linvel: vector(self.velocity.unwrap_or_default())?,
                angvel: vector(self.angular_velocity.unwrap_or_default())?,
            },
        ))
    }
}
