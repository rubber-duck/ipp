use super::*;
use crate::systems::physics::{PhysicsSystem, geometry, plasticity, soft_body};
use rapier3d::{parry::shape::ShapeType, prelude::*};

#[test]
fn registered_shapes_are_local_to_the_host_and_dispatch_as_custom_geometry() {
    let mut extended = PhysicsExtensions::default();
    extended
        .register_shape("test.profile", tapered_prism)
        .unwrap();
    assert!(
        extended
            .register_shape("test.profile", tapered_prism)
            .is_err()
    );
    let spec = r#"{"kind":"custom","name":"test.profile","parameters":{"profile":[[-1,-1],[1,-1],[0,1]],"height":2,"topScale":0.5}}"#;

    let registered_shape = |mut host: crate::HostRuntime| {
        let id = host
            .create_world(Default::default(), &[PhysicsSystem::ID])
            .unwrap();
        let world = host.world_mut(id).unwrap();
        let physics = world.system::<PhysicsSystem>(PhysicsSystem::ID).unwrap();
        geometry::shape(spec, &physics.extensions)
    };

    assert!(registered_shape(crate::HostRuntime::new()).is_err());
    let shape = registered_shape(crate::HostRuntime::with_physics_extensions(extended)).unwrap();
    assert_eq!(shape.shape_type(), ShapeType::Custom);
    assert!(shape.as_support_map().is_some() && shape.as_polygonal_feature_map().is_some());
    assert_eq!(shape.clone_dyn().shape_type(), ShapeType::Custom);
    assert!(shape.mass_properties(1.).mass() > 0.);
}

#[test]
fn yielded_edge_remains_long_after_release_and_recovers_on_reset() {
    let mut world = PhysicsWorld::default();
    let spec = r#"{"vertices":[[0,0,0],[0,-0.5,0],[0,-1,0]],"edges":[[0,1],[1,2]],"pinned":[0,2],"gravityScale":0,"plasticity":{"edges":{"yield":0.01,"creep":60,"max":0.85,"direction":"tension"}}}"#;
    let h = world.insert_soft_body(soft_body::build(spec).unwrap().builder);
    world.soft_bodies[h].set_particle_kinematic_target(2, Vector::Y * -1.7);
    for _ in 0..30 {
        world.step();
    }
    let peaks = plasticity::measure(std::iter::once(&world.soft_bodies[h]));
    assert!(peaks[0] > 0.6, "peak strain {peaks:?}");
    world.soft_bodies[h].material_mut().edge_plastic_yield = 0.;
    world.soft_bodies[h].set_particle_pinned(2, false);
    for _ in 0..60 {
        world.step();
    }
    assert!(world.soft_bodies[h].particle_position(2).y < -1.6);
    world.soft_bodies[h].reset_plasticity();
    world.soft_bodies[h].wake_up();
    for _ in 0..60 {
        world.step();
    }
    assert!((world.soft_bodies[h].particle_position(2).y + 1.).abs() < 0.05);
}

#[test]
fn material_binding_sets_cell_and_bending_parameters_and_validates_domains() {
    let mut world = PhysicsWorld::default();
    let spec = r#"{"vertices":[[0,0,0],[1,0,0],[0,1,0],[0,0,1]],"cells":[[0,1,2,3]],"fem":{"model":"corotational","youngModulus":200,"poissonRatio":0.3},"plasticity":{"cells":{"yield":0.01,"creep":8,"max":0.3},"edges":{"yield":0.1,"creep":2,"max":0.4,"direction":"compression"}}}"#;
    let h = world.insert_soft_body(soft_body::build(spec).unwrap().builder);
    let m = world.soft_bodies[h].material();
    assert_eq!(
        [m.plastic_yield, m.plastic_creep, m.plastic_max],
        [0.01, 8., 0.3]
    );
    assert_eq!(m.edge_plastic_flow, SoftEdgePlasticFlow::Compression);
    assert!(soft_body::build(&spec.replace("\"creep\":8", "\"creep\":-1")).is_err());
}

#[test]
fn tetrahedra_accumulate_and_reset_plastic_stretch_with_both_solvers() {
    for solver in ["fem", "elasticity"] {
        let mut lattice = serde_json::json!({
            "vertices": [[0,0,0],[1,0,0],[0,0,1],[0,1,0],[0.25,0.25,0.25]],
            "cells": [[4,2,1,3],[0,4,1,3],[0,2,4,3],[0,2,1,4]],
            "pinned": [0,1,2,3],
            "gravityScale": 0,
            "plasticity": {"cells":{"yield":0.015,"creep":12,"max":0.5}}
        });
        let material = serde_json::json!({"model":"corotational", "youngModulus":500, "poissonRatio":0.3, "dampingRatio":0.5});
        lattice[solver] = material.clone();
        let mut world = PhysicsWorld::default();
        let h = world.insert_soft_body(soft_body::build(&lattice.to_string()).unwrap().builder);

        world.soft_bodies[h].set_particle_kinematic_target(3, Vector::Y + 0.6 * Vector::X);
        for _ in 0..60 {
            world.step();
        }
        let strain = plasticity::measure(std::iter::once(&world.soft_bodies[h]))[2];
        assert!(strain > 0.08, "{solver} cell plastic stretch: {strain}");
        world.soft_bodies[h].reset_plasticity();
        assert_eq!(
            plasticity::measure(std::iter::once(&world.soft_bodies[h]))[2],
            0.
        );

        lattice["fem"] = material.clone();
        lattice["elasticity"] = material;
        assert!(soft_body::build(&lattice.to_string()).is_err());
    }
}

#[test]
fn registered_callback_samples_its_collider_until_removed() {
    use crate::systems::physics::{
        PhysicsCallbackKind, PhysicsRuntimeCallback, PhysicsStepContext,
        callbacks::RuntimeCallbacks, events::PhysicsEvents,
    };

    struct RadiusTimes(f32);

    impl PhysicsRuntimeCallback for RadiusTimes {
        fn after_step(&self, ctx: &PhysicsStepContext<'_>) -> Option<f32> {
            Some(ctx.world.colliders[ctx.collider].shape().as_ball()?.radius * self.0)
        }
    }

    let owner = EntityId::from_bits(1);
    let spec = r#"{"name":"test.radius","parameters":3}"#;
    let mut extensions = PhysicsExtensions::default();
    assert!(extensions.callback(owner, spec).is_err());
    extensions
        .register_callback("test.radius", |_, value| {
            Ok(ColliderCallback {
                active: ActiveHooks::empty(),
                observe_steps: true,
                program: Box::new(RadiusTimes(parameters(value)?)),
            })
        })
        .unwrap();

    let mut world = PhysicsWorld::default();
    let handle = world.insert_collider(ColliderBuilder::ball(0.5), None);
    let mut events = PhysicsEvents::default();
    let mut callbacks = RuntimeCallbacks::default();
    callbacks.insert(
        owner,
        handle,
        extensions.callback(owner, spec).unwrap().unwrap(),
    );
    events.step(&mut world, &mut callbacks, 1);

    let [result] = callbacks.frame.as_slice() else {
        panic!("expected one callback result")
    };
    assert_eq!(
        (result.owner, result.substep, result.kind, result.value),
        (owner, 1, PhysicsCallbackKind::AfterStep, 1.5)
    );
    callbacks.frame.clear();
    callbacks.remove(owner);
    events.step(&mut world, &mut callbacks, 2);
    assert!(callbacks.frame.is_empty());
}

#[test]
fn custom_dispatcher_is_created_per_world_and_preserves_standard_collision_queries() {
    use rapier3d::parry::query::DefaultQueryDispatcher;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let count = Arc::new(AtomicUsize::new(0));
    let created = count.clone();
    let mut extensions = PhysicsExtensions::default();
    extensions.set_query_dispatcher(move || {
        created.fetch_add(1, Ordering::SeqCst);
        DefaultQueryDispatcher
    });

    for _ in 0..2 {
        let mut world = PhysicsWorld::default();
        extensions.configure(&mut world.narrow_phase);
        let ball = Ball::new(1.);
        assert!(
            world
                .narrow_phase
                .query_dispatcher()
                .intersection_test(&Pose::IDENTITY, &ball, &ball)
                .unwrap()
                .intersecting
        );
    }
    assert_eq!(count.load(Ordering::SeqCst), 2);
}
