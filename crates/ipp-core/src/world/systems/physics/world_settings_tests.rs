use super::*;
use serde_json::json;

#[test]
fn world_settings_map_nested_overrides_and_reset_omitted_values() {
    let mut world = PhysicsWorld::default();
    let settings: PhysicsWorldSettings = serde_json::from_value(json!({
        "gravity": [1.0, -2.0, 3.0],
        "solverIterations": 256,
        "contactFrequency": 12.0,
        "staticContactFrequency": 24.0,
        "femIterations": 4096,
        "recovery": {
            "overlapPatchConstraints": "alongNormal",
            "overlapSplit": 4096,
            "overlapConstraintPace": 0.125
        }
    }))
    .unwrap();
    settings.apply(&mut world).unwrap();

    let p = &world.integration_parameters;
    assert_eq!(world.gravity.to_array(), [1.0, -2.0, 3.0]);
    assert_eq!(p.num_solver_iterations, 256);
    assert_eq!(p.contact_softness.natural_frequency, 12.0);
    assert_eq!(p.static_contact_softness.natural_frequency, 24.0);
    assert_eq!(p.soft_bodies.fem.max_linear_iterations, 4096);
    let recovery = &p.soft_bodies.recovery;
    assert_eq!(
        recovery.overlap_patch_constraints,
        SoftPatchConstraints::AlongNormal
    );
    assert_eq!(recovery.overlap_split, 4096);
    assert_eq!(recovery.overlap_constraint_pace, 0.125);

    PhysicsWorldSettings::default().apply(&mut world).unwrap();
    assert_eq!(world.gravity.to_array(), [0.0, -9.81, 0.0]);
    assert_eq!(
        world.integration_parameters,
        IntegrationParameters::default()
    );
}

#[test]
fn rejected_overrides_leave_gravity_and_every_parameter_untouched() {
    let mut world = PhysicsWorld::default();
    let initial = world.integration_parameters;
    let gravity = world.gravity;
    for mut declaration in [
        json!({"solverIterations": 0}),
        json!({"lengthUnit": 0.0}),
        json!({"staticContactFrequency": -1.0}),
        json!({"femIterations": 4097}),
        json!({"recovery": {"overlapSplit": 4097}}),
        json!({"recovery": {"overlapProgressMargin": -1.0}}),
    ] {
        declaration["gravity"] = json!([0.0, 0.0, 0.0]);
        declaration["coulombFriction"] = json!(false);
        let settings: PhysicsWorldSettings = serde_json::from_value(declaration).unwrap();
        assert_eq!(settings.apply(&mut world), Err(ErrorReason::InvalidValue));
        assert_eq!(world.gravity, gravity);
        assert_eq!(world.integration_parameters, initial);
    }
}
