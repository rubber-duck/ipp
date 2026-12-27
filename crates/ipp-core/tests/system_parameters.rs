//! Explicit System dependencies and callback access on real Host-owned Worlds.

use ipp_core::systems::*;
use std::sync::{Arc, Mutex};

mod support;

struct Fixture<F> {
    id: SystemId,
    dependencies: &'static [SystemDependency],
    create: F,
}

impl<F, T> SystemFactory for Fixture<F>
where
    T: System,
    F: Fn(&SystemInitContext<'_>) -> Result<T, SystemInitError> + Send + Sync,
{
    fn id(&self) -> SystemId {
        self.id
    }

    fn dependencies(&self) -> &[SystemDependency] {
        self.dependencies
    }

    fn create(
        &self,
        context: &mut SystemInitContext<'_>,
    ) -> Result<Box<dyn System>, SystemInitError> {
        Ok(Box::new((self.create)(context)?))
    }
}

fn factory<T: System>(
    id: SystemId,
    dependencies: &'static [SystemDependency],
    create: impl Fn(&SystemInitContext<'_>) -> Result<T, SystemInitError> + Send + Sync + 'static,
) -> Arc<dyn SystemFactory> {
    Arc::new(Fixture {
        id,
        dependencies,
        create,
    })
}

struct Source {
    count: u64,
}

impl Source {
    const ID: SystemId = SystemId("test.parameter-source");
}

impl System for Source {
    fn update(&mut self, _: &mut SystemUpdateContext<'_, '_>) {
        self.count += 1;
    }

    fn save_persistent_state(
        &self,
        context: &mut SystemSaveContext<'_>,
    ) -> Result<Option<SystemPersistentState>, String> {
        *context.bytes = context.bytes.checked_add(8).ok_or("size overflow")?;
        if *context.bytes > context.max_bytes {
            return Err("counter payload exceeds capture limit".into());
        }
        Ok(Some(self.count.to_le_bytes().to_vec()))
    }

    fn load_persistent_state(
        &mut self,
        _context: &mut SystemLoadContext<'_, '_>,
        state: Option<&SystemPersistentState>,
    ) -> Result<(), String> {
        let state = state.ok_or("counter state missing")?;
        self.count = u64::from_le_bytes(
            state
                .as_slice()
                .try_into()
                .map_err(|_| "counter payload length")?,
        );
        Ok(())
    }
}

type Seen = Arc<Mutex<Vec<(ipp_core::WorldId, u64, f64)>>>;

struct Dependent {
    source: SystemDependencyBinding<Source>,
    seen: Seen,
}

impl System for Dependent {
    fn update(&mut self, context: &mut SystemUpdateContext<'_, '_>) {
        let source = context.dependency(self.source).unwrap();
        self.seen
            .lock()
            .unwrap()
            .push((context.world.id(), source.count, context.dt()));
    }
}

fn dependent(seen: Seen) -> Arc<dyn SystemFactory> {
    factory(
        SystemId("test.dependent"),
        &[SystemDependency::Required(Source::ID)],
        move |context| {
            Ok(Dependent {
                source: context.dependency(Source::ID)?,
                seen: seen.clone(),
            })
        },
    )
}

#[test]
fn explicit_dependencies_keep_world_local_order_and_time() {
    let seen = Seen::default();
    let mut factories = compiled_system_factories();
    factories.push(dependent(seen.clone()));
    factories.push(factory(Source::ID, &[], |_| {
        Ok(Source {
            count: 0,
        })
    }));
    let mut host = crate::support::task_scheduler::with_factories(factories).unwrap();
    let one = host
        .create_world(
            Default::default(),
            &[SystemId("test.dependent"), Source::ID],
        )
        .unwrap();
    let two = host
        .create_world(
            Default::default(),
            &[SystemId("test.dependent"), Source::ID],
        )
        .unwrap();
    host.world_mut(one).unwrap().step(0.25).unwrap();
    host.world_mut(one).unwrap().step(0.5).unwrap();
    host.world_mut(two).unwrap().step(0.75).unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        [(one, 1, 0.25), (one, 2, 0.5), (two, 1, 0.75)]
    );
}

#[test]
fn missing_optional_predecessors_are_supported_and_required_ones_rejected() {
    let mut host = ipp_core::HostRuntime::new();
    let id = host
        .create_world(
            Default::default(),
            &[asset_dependencies::AssetDependencySystem::ID],
        )
        .unwrap();
    host.world_mut(id).unwrap().step(0.0).unwrap();
    assert!(matches!(
        host.create_world(Default::default(), &[look_at::LookAtSystem::ID]),
        Err(ipp_core::WorldConstructionError::Systems(
            SystemScheduleError::MissingRequired {
                required: hierarchy::HierarchySystem::ID,
                ..
            }
        ))
    ));

    let mut factories = compiled_system_factories();
    factories.push(dependent(Seen::default()));
    assert!(matches!(
        crate::support::task_scheduler::with_factories(factories),
        Err(SystemScheduleError::MissingRequired {
            required: Source::ID,
            ..
        })
    ));
}

#[test]
fn extension_system_state_round_trips_through_generic_world_file_sections() {
    use ipp_core::services::world_serialization::{WorldGraphSnapshot, WorldLoadOptions};
    let mut factories = compiled_system_factories();
    factories.push(factory(Source::ID, &[], |_| {
        Ok(Source {
            count: 0,
        })
    }));
    let mut host = crate::support::task_scheduler::with_factories(factories).unwrap();
    let original = host
        .create_world(Default::default(), &[Source::ID])
        .unwrap();
    for _ in 0..3 {
        host.world_mut(original).unwrap().step(0.0).unwrap();
    }
    let bytes = host.save_world(original, 77, Default::default()).unwrap();
    let mut snapshot = WorldGraphSnapshot::decode(&bytes, 77, Default::default()).unwrap();
    assert_eq!(
        snapshot.nodes[0].world.systems[Source::ID.0],
        3u64.to_le_bytes()
    );
    let restored = host
        .load_world(
            &bytes,
            77,
            WorldLoadOptions {
                symbolic_id: Some("restored-counter".into()),
                ..Default::default()
            },
            Default::default(),
            Default::default(),
        )
        .unwrap()
        .root
        .id();
    assert_eq!(
        host.world_mut(restored)
            .unwrap()
            .system::<Source>(Source::ID)
            .unwrap()
            .count,
        3
    );
    host.world_mut(restored).unwrap().step(0.0).unwrap();
    assert_eq!(
        host.world_mut(restored)
            .unwrap()
            .system::<Source>(Source::ID)
            .unwrap()
            .count,
        4
    );
    assert_eq!(
        host.world_mut(original)
            .unwrap()
            .system::<Source>(Source::ID)
            .unwrap()
            .count,
        3
    );
    snapshot.nodes[0]
        .world
        .systems
        .insert("test.unselected".into(), vec![1]);
    assert!(snapshot.encode(77, Default::default()).is_err());
    snapshot.nodes[0]
        .world
        .selected_systems
        .push("test.unselected".into());
    let invalid = snapshot.encode(77, Default::default()).unwrap();
    assert!(
        host.load_world(
            &invalid,
            77,
            WorldLoadOptions {
                symbolic_id: Some("invalid-counter".into()),
                ..Default::default()
            },
            Default::default(),
            Default::default()
        )
        .is_err()
    );
}

mod effective_observations {
    use super::*;
    use crate::support::HostWorldTestDriver;
    use crate::support::selection::{ASSETS, CONSTRAINTS, select};
    use ipp_core::{
        Batch, Command, ComponentValue, EntityId, EntityRef,
        components::schema::FieldValue,
        components::{LinearDriver, Scalar},
        services::asset_management::{AssetUpload, AssetUploadIdentity},
        systems::animation::*,
    };
    use std::mem::offset_of;

    type Targets = Arc<Mutex<Option<(EntityId, EntityId)>>>;
    type Observations = Arc<Mutex<Vec<(&'static str, f32)>>>;

    struct EffectiveObserver {
        targets: Targets,
        seen: Observations,
    }

    fn scalar(snapshot: ipp_core::EntitySnapshot) -> f32 {
        // Exhaustive destructuring keeps this callback API on the stored value.
        let ipp_core::EntitySnapshot {
            id: _,
            metadata: _,
            link: _,
            components,
        } = snapshot;
        components
            .iter()
            .find_map(|value| match value {
                ComponentValue::Scalar(value) => Some(value.value),
                _ => None,
            })
            .unwrap()
    }

    impl System for EffectiveObserver {
        fn update(&mut self, context: &mut SystemUpdateContext<'_, '_>) {
            if let Some((_, target)) = *self.targets.lock().unwrap() {
                self.seen.lock().unwrap().push((
                    "typed-update",
                    scalar(context.world.inspect_effective(target).unwrap()),
                ));
            }
        }

        fn after_commit(&mut self, context: &mut SystemCommitContext<'_>) {
            if context.is_evaluated()
                && let Some((source, _)) = *self.targets.lock().unwrap()
            {
                self.seen.lock().unwrap().push((
                    "committed-sample",
                    scalar(context.world().inspect_effective(source).unwrap()),
                ));
            }
        }

        fn before_numeric_update(&mut self, context: &mut SystemNumericContext<'_>) {
            if let Some((source, _)) = *self.targets.lock().unwrap()
                && context
                    .changed_components()
                    .contains(&(source, ComponentValue::SCALAR))
            {
                self.seen.lock().unwrap().push((
                    "numeric-before",
                    scalar(context.world().inspect_effective(source).unwrap()),
                ));
            }
        }

        fn finish_update(
            &mut self,
            context: &mut SystemUpdateContext<'_, '_>,
            _: &mut ipp_core::WorldUpdateReport,
        ) {
            if let Some((_, target)) = *self.targets.lock().unwrap() {
                self.seen.lock().unwrap().push((
                    "finished",
                    scalar(context.world.inspect_effective(target).unwrap()),
                ));
            }
        }

        fn teardown(&mut self, context: &mut SystemTeardownContext<'_>) {
            if let Some((_, target)) = *self.targets.lock().unwrap() {
                self.seen.lock().unwrap().push((
                    "teardown",
                    scalar(context.world.inspect_effective(target).unwrap()),
                ));
            }
        }
    }

    #[test]
    fn scoped_effective_observations_follow_animation_and_constraints_without_authored_claims() {
        let targets = Targets::default();
        let seen = Observations::default();
        let observed_targets = targets.clone();
        let observed_values = seen.clone();
        let mut factories = compiled_system_factories();
        factories.push(factory(
            SystemId("test.effective-observer"),
            &[SystemDependency::Required(SystemId("ipp.constraints"))],
            move |_| {
                Ok(EffectiveObserver {
                    targets: observed_targets.clone(),
                    seen: observed_values.clone(),
                })
            },
        ));
        let mut host = crate::support::task_scheduler::with_factories(factories).unwrap();
        let id = host
            .create_world(
                Default::default(),
                &[
                    select(&[ASSETS, CONSTRAINTS]),
                    vec![SystemId("test.effective-observer")],
                ]
                .concat(),
            )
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
                        ComponentValue::Scalar(Scalar {
                            value: 3.0,
                        }),
                    ),
                    Command::Create {
                        alias: 2,
                        metadata: Default::default(),
                        adopt: false,
                    },
                    Command::insert_value(
                        EntityRef::Alias(2),
                        ComponentValue::Scalar(Scalar {
                            value: 20.0,
                        }),
                    ),
                ],
            })
            .unwrap();
        let created = world.step(0.0).unwrap().outcomes.remove(0).result.unwrap();
        let (source, target) = (created[0].1, created[1].1);
        world
            .enqueue(Batch {
                id: 2,
                operations: vec![Command::insert_value(
                    EntityRef::Handle(target),
                    ComponentValue::LinearDriver(LinearDriver {
                        source,
                        scale: 2.0,
                        bias: 1.0,
                    }),
                )],
            })
            .unwrap();
        world.step(0.0).unwrap().outcomes[0]
            .result
            .as_ref()
            .unwrap();
        let property = AnimationTrackTarget::AnimationProperty(AnimationProperty {
            component: ComponentValue::SCALAR,
            offsets: vec![offset_of!(Scalar, value) as u32],
        });
        let clip = AnimationClip::new(
            1.0,
            vec![AnimationTrack {
                target: property.clone(),
                keys: vec![
                    AnimationKeyframe {
                        time: 0.0,
                        value: AnimationValue::Field(FieldValue::F32(0.0)),
                        interpolation: AnimationInterpolation::Linear,
                    },
                    AnimationKeyframe {
                        time: 1.0,
                        value: AnimationValue::Field(FieldValue::F32(2.0)),
                        interpolation: AnimationInterpolation::Step,
                    },
                ],
            }],
        )
        .unwrap();
        world
            .enqueue_asset(AssetUpload {
                id: 1,
                key: AssetUploadIdentity {
                    kind: ANIMATION_TYPE,
                    asset: 1,
                    variant: 0,
                },
                bytes: clip.encode(),
            })
            .unwrap();
        drop(world);
        host.await_world_upload_for_test(id).assets[0]
            .result
            .as_ref()
            .unwrap();
        let mut world = host.world_mut(id).unwrap();
        let controller = world
            .create_animation_controller(AnimationControllerDescription {
                drivers: vec![AnimationDriverDescription {
                    source: "asset://10/1".into(),
                    variant: 0,
                    track: 0,
                    target: source,
                    property,
                    entity_bindings: Vec::new(),
                    weight: 1.0,
                    additive: false,
                    reference_time: 0.0,
                    repeat: false,
                }],
                ..Default::default()
            })
            .unwrap();
        world
            .enqueue_playback(controller, AnimationPlaybackControl::Play)
            .unwrap();
        world
            .enqueue_playback(controller, AnimationPlaybackControl::Seek(1.0))
            .unwrap();
        *targets.lock().unwrap() = Some((source, target));
        seen.lock().unwrap().clear();
        // The constraint writes before animation, so the target follows the
        // animated source in the next frame.
        world.step(0.0).unwrap();
        world.step(0.0).unwrap();
        let source_snapshot = world.inspect(source).unwrap();
        let target_snapshot = world.inspect(target).unwrap();
        // Storage holds the animated and evaluated values: 3 plus the clip's
        // change of 2, and the constraint's 2 * 5 + 1.
        assert!(
            source_snapshot
                .components
                .contains(&ComponentValue::Scalar(Scalar {
                    value: 5.0
                }))
        );
        assert!(
            target_snapshot
                .components
                .contains(&ComponentValue::Scalar(Scalar {
                    value: 11.0
                }))
        );
        drop(world);
        host.destroy_world(id);
        let values = seen.lock().unwrap();
        assert!(values.contains(&("numeric-before", 3.0)));
        assert!(values.contains(&("typed-update", 11.0)));
        assert!(values.contains(&("finished", 11.0)));
        assert!(values.contains(&("teardown", 11.0)));
    }
}
