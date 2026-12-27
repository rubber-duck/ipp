use super::geometry::{identity, pose, require};
use crate::ErrorReason;
use rapier3d::prelude::*;
use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Joint {
    softness: Option<super::soft_body::Softness>,
    enabled: Option<bool>,
    #[serde(default = "fixed_axes")]
    locked: u8,
    coupled: u8,
    anchor1: [f32; 3],
    anchor2: [f32; 3],
    #[serde(default = "identity")]
    rotation1: [f32; 4],
    #[serde(default = "identity")]
    rotation2: [f32; 4],
    limits: Vec<Limit>,
    motors: Vec<Motor>,
    contacts: bool,
}

fn fixed_axes() -> u8 {
    JointAxesMask::LOCKED_FIXED_AXES.bits()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Limit {
    axis: usize,
    min: f32,
    max: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Motor {
    #[serde(default)]
    force_based: bool,
    axis: usize,
    position: f32,
    velocity: f32,
    stiffness: f32,
    damping: f32,
    max_force: f32,
}

fn axis(i: usize) -> Result<JointAxis, ErrorReason> {
    [
        JointAxis::LinX,
        JointAxis::LinY,
        JointAxis::LinZ,
        JointAxis::AngX,
        JointAxis::AngY,
        JointAxis::AngZ,
    ]
    .get(i)
    .copied()
    .ok_or(ErrorReason::InvalidValue)
}

pub(super) fn build(text: &str) -> Result<GenericJoint, ErrorReason> {
    let j: Joint = serde_json::from_str(text).map_err(|_| ErrorReason::InvalidValue)?;
    let mask = |bits| JointAxesMask::from_bits(bits).ok_or(ErrorReason::InvalidValue);
    let mut joint = GenericJointBuilder::new(mask(j.locked)?)
        .coupled_axes(mask(j.coupled)?)
        .local_frame1(pose(j.anchor1, j.rotation1)?)
        .local_frame2(pose(j.anchor2, j.rotation2)?)
        .contacts_enabled(j.contacts)
        .build();
    if let Some(s) = j.softness {
        let _ = joint.set_softness(s.coefficients()?);
    }
    joint.set_enabled(j.enabled.unwrap_or(true));
    for l in j.limits {
        require(l.min.is_finite() && l.max.is_finite() && l.min <= l.max)?;
        joint.set_limits(axis(l.axis)?, [l.min, l.max]);
    }
    for m in j.motors {
        require(
            [m.position, m.velocity, m.stiffness, m.damping, m.max_force]
                .iter()
                .all(|v| v.is_finite())
                && m.stiffness >= 0.
                && m.damping >= 0.
                && m.max_force >= 0.,
        )?;
        let axis = axis(m.axis)?;
        if m.force_based {
            joint.set_motor_model(axis, MotorModel::ForceBased);
        }
        joint.set_motor(axis, m.position, m.velocity, m.stiffness, m.damping);
        joint.set_motor_max_force(axis, m.max_force);
    }
    Ok(joint)
}

#[cfg(test)]
mod tests {
    use crate::components::{PhysicsJoint, schema::ComponentLifecycle};

    #[test]
    fn multibody_admission_checks_reduced_coordinate_support() {
        for declaration in [r#"{"locked":8}"#, r#"{"locked":0,"coupled":7}"#] {
            let mut joint = PhysicsJoint {
                joint: declaration.into(),
                multibody: true,
                ..Default::default()
            };
            assert!(joint.validate().is_err());
            joint.multibody = false;
            assert!(joint.validate().is_ok());
        }
    }
}
