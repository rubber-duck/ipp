//! Host-step, dependency and lifetime invariants for the Rapier World System.
mod support;

use ipp_core::{
    Batch, Command, ComponentValue, EntityId, EntityRef, WorldContext,
    components::{PhysicsCollider, PhysicsRigidBody, Transform},
    systems::{hierarchy::HierarchySystem, physics::PhysicsSystem},
};
use support::WorldTestDriver;

fn apply(world: &mut WorldContext<'_>, commands: Vec<Command>) {
    world
        .enqueue(Batch {
            id: world.tick() + 1,
            operations: commands,
        })
        .unwrap();
    let report = world.update_for_test(0.).unwrap();
    assert!(report.outcomes[0].result.is_ok(), "{report:?}");
}

fn body(world: &mut WorldContext<'_>, name: &str, y: f32, vx: f32) -> EntityId {
    apply(
        world,
        vec![
            Command::Create {
                alias: 1,
                metadata: ipp_core::EntityMetadata {
                    symbolic_id: Some(name.into()),
                    ..Default::default()
                },
                adopt: false,
            },
            Command::insert_value(
                EntityRef::Alias(1),
                ComponentValue::Transform(Transform {
                    y,
                    ..Default::default()
                }),
            ),
            Command::insert_value(
                EntityRef::Alias(1),
                ComponentValue::PhysicsRigidBody(PhysicsRigidBody {
                    vx,
                    gravity_scale: 0.,
                    ..Default::default()
                }),
            ),
            Command::insert_value(
                EntityRef::Alias(1),
                ComponentValue::PhysicsCollider(Default::default()),
            ),
        ],
    );
    world.lookup_id(name).unwrap()
}

#[test]
fn only_whole_substeps_move_and_excess_host_time_is_bounded() {
    let mut host = support::task_scheduler::host();
    let world = host
        .create_world(
            Default::default(),
            &[HierarchySystem::ID, PhysicsSystem::ID],
        )
        .unwrap();
    let mut world = host.world_mut(world).unwrap();
    let id = body(&mut world, "moving", 2., 6.);
    world.update_for_test(1. / 120.).unwrap();
    assert_eq!(world.world_matrix(id).unwrap()[12], 0.);
    world.update_for_test(1. / 120.).unwrap();
    assert!((world.world_matrix(id).unwrap()[12] - 0.1).abs() < 1e-5);
    world.update_for_test(0.5).unwrap();
    assert!((world.world_matrix(id).unwrap()[12] - 0.5).abs() < 1e-5);
    assert!(
        (world
            .system::<PhysicsSystem>(PhysicsSystem::ID)
            .unwrap()
            .discarded_time()
            - 26. / 60.)
            .abs()
            < 1e-9
    );
}

#[test]
fn collider_references_do_not_rebind_to_reused_generations() {
    let mut host = support::task_scheduler::host();
    let id = host
        .create_world(
            Default::default(),
            &[HierarchySystem::ID, PhysicsSystem::ID],
        )
        .unwrap();
    let mut world = host.world_mut(id).unwrap();
    let first = body(&mut world, "first", 0., 0.);
    apply(
        &mut world,
        vec![
            Command::Create {
                alias: 1,
                metadata: Default::default(),
                adopt: false,
            },
            Command::insert_value(
                EntityRef::Alias(1),
                ComponentValue::PhysicsCollider(PhysicsCollider {
                    body: first,
                    shape: r#"{"kind":"cuboid","half":[1,1,1]}"#.into(),
                    ..Default::default()
                }),
            ),
        ],
    );
    // The original body's extra box would hit this wall halfway through the run.
    // The replacement's half-metre sphere clears it throughout.
    apply(
        &mut world,
        vec![
            Command::Create {
                alias: 1,
                metadata: Default::default(),
                adopt: false,
            },
            Command::insert_value(
                EntityRef::Alias(1),
                ComponentValue::Transform(Transform {
                    x: 1.5,
                    y: 4.,
                    ..Default::default()
                }),
            ),
            Command::insert_value(
                EntityRef::Alias(1),
                ComponentValue::PhysicsRigidBody(PhysicsRigidBody {
                    kind: 1,
                    ..Default::default()
                }),
            ),
            Command::insert_value(
                EntityRef::Alias(1),
                ComponentValue::PhysicsCollider(PhysicsCollider {
                    shape: r#"{"kind":"cuboid","half":[0.1,2,2]}"#.into(),
                    ..Default::default()
                }),
            ),
        ],
    );
    apply(
        &mut world,
        vec![Command::Delete {
            entity: EntityRef::Handle(first),
        }],
    );
    let second = body(&mut world, "replacement", 4., 3.);
    assert_eq!(first.index(), second.index());
    assert_ne!(first, second);
    for _ in 0..16 {
        world.update_for_test(1. / 60.).unwrap();
    }
    assert!((world.world_matrix(second).unwrap()[12] - 0.8).abs() < 1e-5);
}

#[test]
fn worlds_without_physics_reject_its_components() {
    let mut host = support::task_scheduler::host();
    let id = host
        .create_world(Default::default(), &[HierarchySystem::ID])
        .unwrap();
    let mut world = host.world_mut(id).unwrap();
    world
        .enqueue(Batch {
            id: 1,
            operations: vec![
                Command::Create {
                    alias: 1,
                    metadata: Default::default(),
                    adopt: false,
                },
                Command::insert_value(
                    EntityRef::Alias(1),
                    ComponentValue::PhysicsRigidBody(Default::default()),
                ),
            ],
        })
        .unwrap();
    assert!(
        world.update_for_test(0.).unwrap().outcomes[0]
            .result
            .is_err()
    );
}

#[test]
fn restored_bodies_consume_the_saved_fractional_step_in_an_independent_world() {
    let mut host = support::task_scheduler::host();
    let original = host
        .create_world(
            Default::default(),
            &[HierarchySystem::ID, PhysicsSystem::ID],
        )
        .unwrap();
    let original_body = {
        let mut world = host.world_mut(original).unwrap();
        let id = body(&mut world, "traveller", 0., 6.);
        world.update_for_test(1. / 60.).unwrap();
        world.update_for_test(1. / 120.).unwrap();
        id
    };
    let bytes = host.save_world(original, 123, Default::default()).unwrap();
    let copy = host
        .load_world(
            &bytes,
            123,
            ipp_core::services::world_serialization::WorldLoadOptions {
                symbolic_id: Some("physics-copy".into()),
                ..Default::default()
            },
            Default::default(),
            Default::default(),
        )
        .unwrap()
        .root
        .id();
    let mut world = host.world_mut(copy).unwrap();
    let id = world.lookup_id("traveller").unwrap();
    world.update_for_test(1. / 120.).unwrap();
    assert!((world.world_matrix(id).unwrap()[12] - 0.2).abs() < 1e-5);
    drop(world);
    assert!(
        (host
            .world_mut(original)
            .unwrap()
            .world_matrix(original_body)
            .unwrap()[12]
            - 0.1)
            .abs()
            < 1e-5
    );
}

#[test]
fn queries_see_insertions_teleports_and_removals_without_advancing_time() {
    let mut host = support::task_scheduler::host();
    let world = host
        .create_world(
            Default::default(),
            &[HierarchySystem::ID, PhysicsSystem::ID],
        )
        .unwrap();
    let mut world = host.world_mut(world).unwrap();
    let moving = body(&mut world, "target", 0., 0.);
    let ray = |world: &WorldContext<'_>| {
        world
            .system::<PhysicsSystem>(PhysicsSystem::ID)
            .unwrap()
            .query_batch(
                r#"[{"op":{"kind":"ray","origin":[0,4,0],"direction":[0,-1,0],"distance":10}}]"#,
            )
            .unwrap()
            .remove(0)
    };
    assert_eq!(ray(&world)[0].collider, moving);
    assert_eq!(ray(&world)[0].distance, 3.5);

    apply(
        &mut world,
        vec![Command::insert_value(
            EntityRef::Handle(moving),
            ComponentValue::Transform(Transform {
                y: 2.,
                ..Default::default()
            }),
        )],
    );
    assert_eq!(ray(&world)[0].distance, 1.5);

    apply(
        &mut world,
        vec![Command::Delete {
            entity: EntityRef::Handle(moving),
        }],
    );
    assert!(ray(&world).is_empty());
}

#[test]
fn removed_sensor_reports_separation_with_the_retired_entity_generation() {
    let mut host = support::task_scheduler::host();
    let world = host
        .create_world(
            Default::default(),
            &[HierarchySystem::ID, PhysicsSystem::ID],
        )
        .unwrap();
    let mut world = host.world_mut(world).unwrap();
    let a = body(&mut world, "a", 0., 0.);
    let b = body(&mut world, "b", 0., 0.);
    apply(
        &mut world,
        vec![Command::insert_value(
            EntityRef::Handle(a),
            ComponentValue::PhysicsCollider(PhysicsCollider {
                events: true,
                sensor: true,
                ..Default::default()
            }),
        )],
    );
    let report = world.update_for_test(1. / 60.).unwrap();
    assert_eq!(report.physics_collisions.len(), 1);
    assert!(report.physics_collisions[0].started && report.physics_collisions[0].sensor);

    apply(
        &mut world,
        vec![Command::Delete {
            entity: EntityRef::Handle(a),
        }],
    );
    let replacement = body(&mut world, "a2", 10., 0.);
    assert_eq!(replacement.index(), a.index());
    let report = world.update_for_test(1. / 60.).unwrap();
    assert_eq!(report.physics_collisions.len(), 1);
    let edge = &report.physics_collisions[0];
    assert!(!edge.started && edge.removed && edge.sensor);
    assert!(edge.colliders.contains(&a) && edge.colliders.contains(&b));
}

#[test]
fn one_world_frame_keeps_both_edges_of_a_brief_sensor_crossing() {
    let mut host = support::task_scheduler::host();
    let world = host
        .create_world(
            Default::default(),
            &[HierarchySystem::ID, PhysicsSystem::ID],
        )
        .unwrap();
    let mut world = host.world_mut(world).unwrap();
    let sensor = body(&mut world, "sensor", 0., 0.);
    let mover = body(&mut world, "mover", 0., 60.);
    apply(
        &mut world,
        vec![
            Command::insert_value(
                EntityRef::Handle(sensor),
                ComponentValue::PhysicsCollider(PhysicsCollider {
                    events: true,
                    sensor: true,
                    ..Default::default()
                }),
            ),
            Command::insert_value(
                EntityRef::Handle(mover),
                ComponentValue::Transform(Transform {
                    x: -1.5,
                    ..Default::default()
                }),
            ),
        ],
    );
    let report = world.update_for_test(4. / 60.).unwrap();
    let edges = report.physics_collisions;
    assert_eq!(edges.len(), 2);
    assert!(edges[0].started && !edges[1].started && edges[0].substep < edges[1].substep);
}

#[test]
fn live_particle_loads_round_trip_at_the_same_mutation_cut() {
    use ipp_core::{components::PhysicsSoftBody, systems::physics::PhysicsAction};
    let mut host = support::task_scheduler::host();
    let source = host
        .create_world(
            Default::default(),
            &[HierarchySystem::ID, PhysicsSystem::ID],
        )
        .unwrap();
    let name = "saved-particle";
    let before = {
        let mut w = host.world_mut(source).unwrap();
        apply(
            &mut w,
            vec![
                Command::Create {
                    alias: 1,
                    metadata: ipp_core::EntityMetadata {
                        symbolic_id: Some(name.into()),
                        ..Default::default()
                    },
                    adopt: false,
                },
                Command::insert_value(
                    EntityRef::Alias(1),
                    ComponentValue::PhysicsSoftBody(PhysicsSoftBody {
                        lattice:
                            r#"{"vertices":[[0,0,0],[1,0,0]],"edges":[[0,1]],"gravityScale":0}"#
                                .into(),
                        ..Default::default()
                    }),
                ),
            ],
        );
        let id = w.lookup_id(name).unwrap();
        w.enqueue_system_command_with_reply(
            PhysicsSystem::ID,
            1,
            1,
            PhysicsAction {
                request_id: 1,
                body: id,
                description: r#"{"kind":"particleState","particle":0,"velocity":[2,0,0]}"#.into(),
            },
        )
        .unwrap();
        w.update_for_test(1. / 60.).unwrap();
        particle_observation(&w, id)
    };
    let bytes = host.save_world(source, 123, Default::default()).unwrap();
    let restored = host
        .load_world(
            &bytes,
            123,
            ipp_core::services::world_serialization::WorldLoadOptions {
                symbolic_id: Some("soft-copy".into()),
                ..Default::default()
            },
            Default::default(),
            Default::default(),
        )
        .unwrap()
        .root
        .id();
    let mut w = host.world_mut(restored).unwrap();
    let id = w.lookup_id(name).unwrap();
    assert_eq!(particle_observation(&w, id), before);
    w.update_for_test(1. / 60.).unwrap();
    assert_ne!(particle_observation(&w, id), before);
}

fn particle_observation(w: &WorldContext<'_>, id: EntityId) -> String {
    let spec = format!(
        r#"[{{"kind":"soft","target":"{}","elements":"particles"}}]"#,
        id.to_bits()
    );
    w.system::<PhysicsSystem>(PhysicsSystem::ID)
        .unwrap()
        .read_batch(&spec, 65536)
        .unwrap()
}

fn jump_samples(intervals: &[f64], ceiling: bool) -> Vec<f32> {
    use ipp_core::{components::PhysicsCharacterController, systems::physics::PhysicsAction};

    let mut host = support::task_scheduler::host();
    let world = host
        .create_world(
            Default::default(),
            &[HierarchySystem::ID, PhysicsSystem::ID],
        )
        .unwrap();
    let mut world = host.world_mut(world).unwrap();

    for y in [-0.5, 1.27].into_iter().take(if ceiling {
        2
    } else {
        1
    }) {
        apply(
            &mut world,
            vec![
                Command::Create {
                    alias: 1,
                    metadata: Default::default(),
                    adopt: false,
                },
                Command::insert_value(
                    EntityRef::Alias(1),
                    ComponentValue::PhysicsCollider(PhysicsCollider {
                        standalone: true,
                        y,
                        shape: r#"{"kind":"cuboid","half":[8,0.5,8]}"#.into(),
                        ..Default::default()
                    }),
                ),
            ],
        );
    }

    apply(
        &mut world,
        vec![
            Command::Create {
                alias: 1,
                metadata: ipp_core::EntityMetadata {
                    symbolic_id: Some("jumper".into()),
                    ..Default::default()
                },
                adopt: false,
            },
            Command::insert_value(
                EntityRef::Alias(1),
                ComponentValue::Transform(Transform {
                    y: 0.31,
                    ..Default::default()
                }),
            ),
            Command::insert_value(
                EntityRef::Alias(1),
                ComponentValue::PhysicsRigidBody(PhysicsRigidBody {
                    kind: 2,
                    ..Default::default()
                }),
            ),
            Command::insert_value(
                EntityRef::Alias(1),
                ComponentValue::PhysicsCollider(PhysicsCollider {
                    shape: r#"{"kind":"capsule","a":[0,-0.19,0],"b":[0,0.19,0],"radius":0.11}"#
                        .into(),
                    sensor: true,
                    ..Default::default()
                }),
            ),
            Command::insert_value(
                EntityRef::Alias(1),
                ComponentValue::PhysicsCharacterController(PhysicsCharacterController {
                    vx: 0.41,
                    options: r#"{"gravity":10.125,"offset":0.005,"reportHits":true}"#.into(),
                    ..Default::default()
                }),
            ),
        ],
    );

    let id = world.lookup_id("jumper").unwrap();
    let dt = 1. / 60.;
    world.update_for_test(4. * dt).unwrap();
    let base = world.world_matrix(id).unwrap()[13];
    let mut samples = Vec::new();

    for request in 1..=2 {
        world
            .enqueue_system_command_with_reply(
                PhysicsSystem::ID,
                1,
                request,
                PhysicsAction {
                    request_id: request,
                    body: id,
                    description: r#"{"kind":"characterJump","speed":2.7}"#.into(),
                },
            )
            .unwrap();

        // Start on a render frame that has no physics step. The second
        // request arrives in mid-air and must not extend or restart flight.
        world.update_for_test(0.).unwrap();
        for &interval in intervals {
            world.update_for_test(interval * dt).unwrap();
            samples.push(world.world_matrix(id).unwrap()[13] - base);
        }
    }

    samples
}

#[test]
fn grounded_jump_uses_fixed_time_across_render_cadences() {
    // At 2.7 m/s with g = 10.125, the apex is exactly step 16 and
    // we return to the launch height at step 32.
    let reference = jump_samples(&[1.; 16], false);
    for (i, &y) in reference.iter().enumerate() {
        let t = (i + 1) as f32 / 60.;
        let expected = 2.7 * t - 0.5 * 10.125 * t * t;
        assert!(
            (y - expected).abs() < 0.001,
            "step {}: {y} vs {expected}",
            i + 1
        );
    }

    for intervals in [
        vec![0.5; 32],
        vec![2.; 8],
        vec![4.; 4],
        vec![1., 3., 4., 2., 2., 1., 3.],
        // Long frames discard excess time at the four-substep cap.
        vec![6.; 4],
    ] {
        let samples = jump_samples(&intervals, false);
        let mut elapsed = 0_f64;
        for (&height, &interval) in samples.iter().zip(intervals.iter().cycle()) {
            elapsed += interval.min(4.);
            let step = elapsed.floor() as usize;
            let expected = if step == 0 {
                0.
            } else {
                reference[step - 1]
            };
            assert!(
                (height - expected).abs() < 0.001,
                "{intervals:?} at step {step}: {height} vs {expected}"
            );
        }
        assert_eq!(elapsed, 32.);
    }
}

#[test]
fn jump_loses_upward_speed_on_ceiling_contact() {
    let heights = jump_samples(&[1.; 16], true);
    assert!((0.15..0.17).contains(&heights[6]), "{heights:?}");
    assert!(heights[12] < 0.11, "{heights:?}");
    assert!(heights.last().unwrap().abs() < 0.001, "{heights:?}");
}

#[test]
fn physics_reads_accept_the_exact_encoded_length() {
    let physics = PhysicsSystem::default();
    for spec in [
        r#"[{"kind":"world"}]"#,
        r#"[{"kind":"world"},{"kind":"world"}]"#,
    ] {
        let reply = physics.read_batch(spec, 65536).unwrap();
        let size = reply.len();
        let items: Vec<serde_json::Value> = serde_json::from_str(&reply).unwrap();
        assert_eq!(items.len(), spec.matches("world").count());
        assert_eq!(
            physics.read_batch(spec, size - 1),
            Err(ipp_core::ErrorReason::Capacity)
        );
        assert_eq!(physics.read_batch(spec, size).unwrap(), reply);
        assert_eq!(physics.read_batch(spec, size + 1).unwrap(), reply);
    }
}
