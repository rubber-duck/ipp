use super::geometry::{require, vector};
use crate::ErrorReason;
use rapier3d::prelude::*;
use serde::{Deserialize, Serialize};

// Keep each optional setting beside its Rapier destination and bound.
// Both calls target a fresh IntegrationParameters until all checks pass.
macro_rules! apply_settings {
    ($source:expr; $($setting:ident => $target:expr $(, $check:expr)?;)+) => {
        $(
            if let Some(value) = $source.$setting {
                $(require(($check)(value))?;)?
                $target = value;
            }
        )+
    };
}

fn positive(v: f32) -> bool {
    v.is_finite() && v > 0.0
}

fn nonnegative(v: f32) -> bool {
    v.is_finite() && v >= 0.0
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Patch {
    Keep,
    StandDown,
    AlongNormal,
}

#[derive(Default, Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct Recovery {
    authored_velocity_margin: Option<bool>,
    edge_speculation: Option<bool>,
    inverted_cell_detection: Option<bool>,
    self_crossing_detection: Option<bool>,
    detection_motion_gating: Option<bool>,
    cross_body_detection: Option<bool>,
    self_stand_down: Option<bool>,
    cross_body_expel_gate: Option<bool>,
    edge_stand_down: Option<bool>,
    crossing_repulsion: Option<bool>,
    crossing_repulsion_guide: Option<bool>,
    crossing_repulsion_self_guide: Option<bool>,
    recovery_pace: Option<f32>,
    overlap_constraints: Option<bool>,
    overlap_rigid: Option<bool>,
    overlap_skip_self_tangled: Option<bool>,
    overlap_edge_stand_down: Option<bool>,
    overlap_constraint_pace: Option<f32>,
    overlap_patch_constraints: Option<Patch>,
    overlap_skin_volume: Option<bool>,
    overlap_kept_depth: Option<f32>,
    overlap_self_regions: Option<bool>,
    overlap_normal_push: Option<bool>,
    overlap_multi_volume: Option<bool>,
    overlap_split: Option<u32>,
    overlap_patience: Option<u32>,
    overlap_progress_margin: Option<f32>,
}

impl Recovery {
    fn apply(&self, out: &mut SoftRecoverySettings) -> Result<(), ErrorReason> {
        apply_settings!(self;
            authored_velocity_margin => out.authored_velocity_margin;
            edge_speculation => out.edge_speculation;
            inverted_cell_detection => out.inverted_cell_detection;
            self_crossing_detection => out.self_crossing_detection;
            detection_motion_gating => out.detection_motion_gating;
            cross_body_detection => out.cross_body_detection;
            self_stand_down => out.self_stand_down;
            cross_body_expel_gate => out.cross_body_expel_gate;
            edge_stand_down => out.edge_stand_down;
            crossing_repulsion => out.crossing_repulsion;
            crossing_repulsion_guide => out.crossing_repulsion_guide;
            crossing_repulsion_self_guide => out.crossing_repulsion_self_guide;
            recovery_pace => out.recovery_pace, nonnegative;
            overlap_constraints => out.overlap_constraints;
            overlap_rigid => out.overlap_rigid;
            overlap_skip_self_tangled => out.overlap_skip_self_tangled;
            overlap_edge_stand_down => out.overlap_edge_stand_down;
            overlap_constraint_pace => out.overlap_constraint_pace, nonnegative;
            overlap_skin_volume => out.overlap_skin_volume;
            overlap_kept_depth => out.overlap_kept_depth, nonnegative;
            overlap_self_regions => out.overlap_self_regions;
            overlap_normal_push => out.overlap_normal_push;
            overlap_multi_volume => out.overlap_multi_volume;
            overlap_split => out.overlap_split, |v| v <= 4096;
            overlap_patience => out.overlap_patience, |v| v <= 4096;
            overlap_progress_margin => out.overlap_progress_margin, nonnegative;
        );

        if let Some(v) = self.overlap_patch_constraints {
            out.overlap_patch_constraints = match v {
                Patch::Keep => SoftPatchConstraints::Keep,
                Patch::StandDown => SoftPatchConstraints::StandDown,
                Patch::AlongNormal => SoftPatchConstraints::AlongNormal,
            };
        }
        Ok(())
    }
}

/// World-wide settings applied as a complete declaration; omitted values use Rapier defaults.
#[derive(Default, Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub(super) struct PhysicsWorldSettings {
    gravity: Option<[f32; 3]>,
    recovery: Option<Recovery>,
    coulomb_friction: Option<bool>,
    solver_iterations: Option<usize>,
    pgs_iterations: Option<usize>,
    stabilization_iterations: Option<usize>,
    ccd_substeps: Option<usize>,
    min_ccd_dt: Option<f32>,
    length_unit: Option<f32>,
    warmstart: Option<f32>,
    allowed_error: Option<f32>,
    max_correction: Option<f32>,
    prediction_distance: Option<f32>,
    max_velocity: Option<f32>,
    contact_clustering: Option<bool>,
    contact_recycling: Option<bool>,
    recycle_distance: Option<f32>,
    friction_in_bias_pass: Option<bool>,
    warmstart_joints: Option<bool>,
    fem_tolerance: Option<f32>,
    fem_iterations: Option<usize>,
    fem_dense_dofs: Option<usize>,
    soft_extra_steps: Option<usize>,
    resweep_strain: Option<f32>,
    contact_stiffening: Option<f32>,
    contact_frequency: Option<f32>,
    contact_damping: Option<f32>,
    static_contact_frequency: Option<f32>,
    static_contact_damping: Option<f32>,
}

impl PhysicsWorldSettings {
    pub fn apply(&self, world: &mut PhysicsWorld) -> Result<(), ErrorReason> {
        let gravity = vector(self.gravity.unwrap_or([0., -9.81, 0.]))?;
        let mut parameters = IntegrationParameters::default();
        if let Some(coulomb) = self.coulomb_friction {
            parameters.friction_model = if coulomb {
                FrictionModel::Coulomb
            } else {
                FrictionModel::Simplified
            };
        }

        apply_settings!(self;
            solver_iterations => parameters.num_solver_iterations, |v| (1..=256).contains(&v);
            pgs_iterations => parameters.num_internal_pgs_iterations, |v| (1..=256).contains(&v);
            stabilization_iterations => parameters.num_internal_stabilization_iterations, |v| (0..=256).contains(&v);
            ccd_substeps => parameters.max_ccd_substeps, |v| (0..=256).contains(&v);
            min_ccd_dt => parameters.min_ccd_dt, positive;
            length_unit => parameters.length_unit, positive;
            warmstart => parameters.warmstart_coefficient, |v| (0.0..=1.0).contains(&v);
            allowed_error => parameters.normalized_allowed_linear_error, nonnegative;
            max_correction => parameters.normalized_max_corrective_velocity, nonnegative;
            prediction_distance => parameters.normalized_prediction_distance, nonnegative;
            max_velocity => parameters.normalized_max_linear_velocity, positive;
            contact_clustering => parameters.contact_clustering;
            contact_recycling => parameters.contact_recycling;
            recycle_distance => parameters.normalized_contact_recycle_distance, nonnegative;
            friction_in_bias_pass => parameters.friction_in_bias_pass;
            warmstart_joints => parameters.warmstart_joints;
            fem_tolerance => parameters.soft_bodies.fem.linear_tolerance, positive;
            fem_iterations => parameters.soft_bodies.fem.max_linear_iterations, |v| (1..=4096).contains(&v);
            fem_dense_dofs => parameters.soft_bodies.fem.max_dense_dofs, |v| (0..=4096).contains(&v);
            soft_extra_steps => parameters.soft_bodies.max_extra_substeps, |v| (0..=256).contains(&v);
            resweep_strain => parameters.soft_bodies.resweep_strain, nonnegative;
            contact_stiffening => parameters.soft_bodies.contact_stiffening, nonnegative;
            contact_frequency => parameters.contact_softness.natural_frequency, nonnegative;
            contact_damping => parameters.contact_softness.damping_ratio, nonnegative;
            static_contact_frequency => parameters.static_contact_softness.natural_frequency, nonnegative;
            static_contact_damping => parameters.static_contact_softness.damping_ratio, nonnegative;
        );

        if let Some(r) = &self.recovery {
            r.apply(&mut parameters.soft_bodies.recovery)?;
        }

        world.gravity = gravity;
        world.integration_parameters = parameters;
        Ok(())
    }
}

#[cfg(test)]
#[path = "world_settings_tests.rs"]
mod tests;
