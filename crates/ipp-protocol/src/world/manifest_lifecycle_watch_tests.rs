use super::*;
use crate::world::lifecycle_watch::{self as wire, LifecycleWatchChange, LifecycleWatchRequest};
use ipp_core::systems::lifecycle_publisher::*;

fn world(id: u64, incarnation: u64) -> ManifestValue {
    manifest_layout(
        "world-reference",
        [
            ("id", ManifestValue::U64(id)),
            ("incarnation", ManifestValue::U64(incarnation)),
        ],
    )
}

pub(super) fn requests(covered: &mut BTreeSet<&'static str>) {
    value_request(covered);
    let fixture = ManifestFixture::new(
        "request-lifecycle-watch",
        [
            ("session", ManifestValue::U64(7)),
            ("request_id", ManifestValue::U64(3)),
            ("tag", ManifestValue::Tag("REQUEST_LIFECYCLE_WATCH")),
            ("world", world(3, 5)),
            (
                "change",
                manifest_layout(
                    "lifecycle-watch-remove",
                    [
                        ("tag", ManifestValue::Tag("LIFECYCLE_WATCH_REMOVE")),
                        ("output", ManifestValue::U64(9)),
                        (
                            "generations",
                            ManifestValue::List(vec![ManifestValue::U64(2), ManifestValue::U64(6)]),
                        ),
                    ],
                ),
            ),
        ],
    );
    let mut bytes = encode_manifest_fixture(&fixture, covered);
    assert_eq!(
        decode_request(&bytes, 7).unwrap().body,
        RequestBody::LifecycleWatch(LifecycleWatchRequest {
            world: crate::references::WorldReference {
                id: 3,
                incarnation: 5
            },
            change: LifecycleWatchChange::Remove {
                output: 9,
                generations: vec![2, 6]
            },
        })
    );
    let end = bytes.len();
    bytes[end - 8..].copy_from_slice(&2u64.to_le_bytes());
    assert!(decode_request(&bytes, 7).is_err());
}

/// A value target names ascending schema field offsets and selects only value changes.
fn value_request(covered: &mut BTreeSet<&'static str>) {
    let add = |fields: &[u32], lifetime: bool| {
        ManifestFixture::new(
            "request-lifecycle-watch",
            [
                ("session", ManifestValue::U64(7)),
                ("request_id", ManifestValue::U64(4)),
                ("tag", ManifestValue::Tag("REQUEST_LIFECYCLE_WATCH")),
                ("world", world(3, 5)),
                (
                    "change",
                    manifest_layout(
                        "lifecycle-watch-add",
                        [
                            ("tag", ManifestValue::Tag("LIFECYCLE_WATCH_ADD")),
                            (
                                "members",
                                ManifestValue::List(vec![target_layout(lifetime, fields)]),
                            ),
                        ],
                    ),
                ),
            ],
        )
    };
    for (fields, lifetime) in [(&[0, 12][..], false), (&[0, 12][..], true), (&[], true)] {
        let mut bytes = encode_manifest_fixture(&add(fields, lifetime), covered);
        assert_eq!(
            decode_request(&bytes, 7).unwrap().body,
            RequestBody::LifecycleWatch(LifecycleWatchRequest {
                world: crate::references::WorldReference {
                    id: 3,
                    incarnation: 5
                },
                change: LifecycleWatchChange::Add(vec![LifecycleWatchTarget {
                    entity: EntityId::from_bits(99),
                    component: 1,
                    lifetime,
                    fields: fields.into()
                }]),
            })
        );
        for length in 0..bytes.len() {
            assert!(decode_request(&bytes[..length], 7).is_err());
        }
        bytes.push(0);
        assert!(decode_request(&bytes, 7).is_err());
    }
    for fields in [&[][..], &[12, 12], &[12, 0]] {
        let bytes = encode_manifest_fixture(&add(fields, false), covered);
        assert!(decode_request(&bytes, 7).is_err());
    }
}

fn target_layout(lifetime: bool, fields: &[u32]) -> ManifestValue {
    manifest_layout(
        "lifecycle-watch-target",
        [
            ("entity", ManifestValue::U64(99)),
            ("component", ManifestValue::U16(1)),
            ("lifetime", ManifestValue::Bool(lifetime)),
            (
                "fields",
                ManifestValue::List(fields.iter().copied().map(ManifestValue::U32).collect()),
            ),
        ],
    )
}

fn record(body: LifecycleWatchRecordBody) -> LifecycleWatchRecord {
    let mut host = ipp_core::HostRuntime::new();
    let id = host.create_world(Default::default(), &[]).unwrap();
    LifecycleWatchRecord {
        world: host.world_ref(id).unwrap(),
        session: 7,
        body,
    }
}

fn assert_record(
    record: LifecycleWatchRecord,
    expected: ManifestValue,
    request: u64,
    covered: &mut BTreeSet<&'static str>,
) {
    let fixture = ManifestFixture::new(
        "response-lifecycle-watch",
        [
            ("session", ManifestValue::U64(7)),
            ("request_id", ManifestValue::U64(request)),
            ("tick", ManifestValue::U64(0)),
            ("tag", ManifestValue::Tag("RESPONSE_LIFECYCLE_WATCH")),
            (
                "world",
                world(record.world.id().0, record.world.incarnation()),
            ),
            ("output", ManifestValue::U64(9)),
            ("record", expected),
        ],
    );
    let expected = encode_manifest_fixture(&fixture, covered);
    let size = wire::encoded_size(9, &record).unwrap();
    assert_eq!(size, expected.len());
    let mut bytes = Vec::with_capacity(size);
    wire::encode_into(9, &record, &mut bytes).unwrap();
    assert_eq!(bytes, expected);
    assert!(wire::encode_into(9, &record, &mut Vec::new()).is_err());
}

pub(super) fn responses(covered: &mut BTreeSet<&'static str>) {
    value_responses(covered);
    assert_record(
        record(LifecycleWatchRecordBody::Acknowledgement {
            request: 2,
            action: LifecycleMembershipAction::Add,
            cut: None,
            result: LifecycleMembershipResult::Cancelled,
        }),
        manifest_layout(
            "lifecycle-watch-ack",
            [
                ("tag", ManifestValue::Tag("LIFECYCLE_WATCH_ACK")),
                ("action", ManifestValue::Tag("LIFECYCLE_WATCH_ADD")),
                ("cut", ManifestValue::None),
                (
                    "result",
                    manifest_layout(
                        "lifecycle-watch-cancelled",
                        [("tag", ManifestValue::Tag("LIFECYCLE_MEMBERSHIP_CANCELLED"))],
                    ),
                ),
            ],
        ),
        2,
        covered,
    );
    for (observation, layout) in std::iter::once((
        LifecycleObservation::Entity {
            entity: EntityId::from_bits(99),
            kind: EntityLifecycleKind::Deleted,
        },
        manifest_layout(
            "lifecycle-entity",
            [
                ("tag", ManifestValue::Tag("LIFECYCLE_ENTITY_DELETED")),
                ("entity", ManifestValue::U64(99)),
            ],
        ),
    ))
    .chain(
        [
            (
                ComponentLifecycleKind::Inserted,
                "LIFECYCLE_COMPONENT_INSERTED",
                None,
                Some(12),
            ),
            (
                ComponentLifecycleKind::Replaced,
                "LIFECYCLE_COMPONENT_REPLACED",
                Some(11),
                Some(12),
            ),
            (
                ComponentLifecycleKind::Removed,
                "LIFECYCLE_COMPONENT_REMOVED",
                Some(12),
                None,
            ),
        ]
        .into_iter()
        .map(|(kind, tag, previous_incarnation, incarnation)| {
            (
                LifecycleObservation::Component {
                    entity: EntityId::from_bits(99),
                    component: 1,
                    kind,
                    previous_incarnation,
                    incarnation,
                },
                manifest_layout(
                    "lifecycle-component",
                    [
                        ("tag", ManifestValue::Tag(tag)),
                        ("entity", ManifestValue::U64(99)),
                        ("component", ManifestValue::U16(1)),
                        (
                            "previous_incarnation",
                            ManifestValue::U64(previous_incarnation.unwrap_or(0)),
                        ),
                        ("incarnation", ManifestValue::U64(incarnation.unwrap_or(0))),
                    ],
                ),
            )
        }),
    ) {
        assert_record(
            record(LifecycleWatchRecordBody::Event {
                member: LifecycleWatchId {
                    output: 9,
                    generation: 4,
                },
                sequence: 6,
                tick: 8,
                observation,
            }),
            manifest_layout(
                "lifecycle-watch-event",
                [
                    ("tag", ManifestValue::Tag("LIFECYCLE_WATCH_EVENT")),
                    ("generation", ManifestValue::U64(4)),
                    ("sequence", ManifestValue::U64(6)),
                    ("tick", ManifestValue::U64(8)),
                    ("observation", layout),
                ],
            ),
            0,
            covered,
        );
    }
}

/// A value baseline echoes its whole target; value records carry snapshot fields or absence.
fn value_responses(covered: &mut BTreeSet<&'static str>) {
    use ipp_core::components::schema::FieldValue;

    let target = LifecycleWatchTarget {
        entity: EntityId::from_bits(99),
        component: 1,
        lifetime: false,
        fields: vec![0, 12].into(),
    };
    let applied = record(LifecycleWatchRecordBody::Acknowledgement {
        request: 4,
        action: LifecycleMembershipAction::Add,
        cut: Some((2, 3)),
        result: LifecycleMembershipResult::Applied(vec![LifecycleMembershipBaseline {
            member: LifecycleWatchId {
                output: 9,
                generation: 5,
            },
            target: target.clone(),
            lifetime: LifecycleTargetLifetime::Component {
                entity_live: true,
                incarnation: Some(11),
            },
        }]),
    });
    let ack_bytes = wire::encoded_size(9, &applied).unwrap();
    assert_record(
        applied,
        manifest_layout(
            "lifecycle-watch-ack",
            [
                ("tag", ManifestValue::Tag("LIFECYCLE_WATCH_ACK")),
                ("action", ManifestValue::Tag("LIFECYCLE_WATCH_ADD")),
                (
                    "cut",
                    ManifestValue::Some(Box::new(manifest_layout(
                        "lifecycle-watch-cut",
                        [
                            ("sequence", ManifestValue::U64(2)),
                            ("tick", ManifestValue::U64(3)),
                        ],
                    ))),
                ),
                (
                    "result",
                    manifest_layout(
                        "lifecycle-watch-applied",
                        [
                            ("tag", ManifestValue::Tag("LIFECYCLE_MEMBERSHIP_APPLIED")),
                            (
                                "baselines",
                                ManifestValue::List(vec![manifest_layout(
                                    "lifecycle-watch-baseline",
                                    [
                                        ("generation", ManifestValue::U64(5)),
                                        ("target", target_layout(false, &[0, 12])),
                                        (
                                            "lifetime",
                                            manifest_layout(
                                                "lifecycle-lifetime-component",
                                                [
                                                    (
                                                        "tag",
                                                        ManifestValue::Tag(
                                                            "LIFECYCLE_LIFETIME_COMPONENT",
                                                        ),
                                                    ),
                                                    ("entity_live", ManifestValue::Bool(true)),
                                                    ("incarnation", ManifestValue::U64(11)),
                                                ],
                                            ),
                                        ),
                                    ],
                                )]),
                            ),
                        ],
                    ),
                ),
            ],
        ),
        4,
        covered,
    );
    // The encoding bound Core charges covers the ACK with its echoed value target.
    let encoding = wire::LIFECYCLE_WATCH_ENCODING;
    assert!(
        ack_bytes <= encoding.acknowledgement_bytes + encoding.baseline_capacity(&target).unwrap()
    );
    assert_eq!(
        encoding.baseline_capacity(&target),
        Some(encoding.baseline_bytes + 2 * encoding.baseline_field_bytes)
    );

    let values = vec![
        (0, FieldValue::F32(1.5)),
        (12, FieldValue::String("label".into())),
    ];
    let value_record = record(LifecycleWatchRecordBody::Value {
        member: LifecycleWatchId {
            output: 9,
            generation: 5,
        },
        tick: 6,
        values: Some(values.clone()),
    });
    let value_bytes = wire::encoded_size(9, &value_record).unwrap();
    assert_record(
        value_record,
        manifest_layout(
            "lifecycle-watch-value-record",
            [
                ("tag", ManifestValue::Tag("LIFECYCLE_WATCH_VALUE_RECORD")),
                ("generation", ManifestValue::U64(5)),
                ("tick", ManifestValue::U64(6)),
                (
                    "values",
                    ManifestValue::Some(Box::new(manifest_layout(
                        "lifecycle-watch-values",
                        [(
                            "fields",
                            ManifestValue::List(vec![
                                manifest_snapshot_field(
                                    0,
                                    manifest_typed_value(
                                        "snapshot-value-f32",
                                        "SNAPSHOT_VALUE_F32",
                                        ManifestValue::F32(1.5),
                                    ),
                                ),
                                manifest_snapshot_field(
                                    12,
                                    manifest_typed_value(
                                        "snapshot-value-string",
                                        "SNAPSHOT_VALUE_STRING",
                                        ManifestValue::String("label".into()),
                                    ),
                                ),
                            ]),
                        )],
                    ))),
                ),
            ],
        ),
        0,
        covered,
    );
    assert!(value_bytes <= encoding.value_capacity(Some(&values)).unwrap());
    assert_record(
        record(LifecycleWatchRecordBody::Value {
            member: LifecycleWatchId {
                output: 9,
                generation: 5,
            },
            tick: 7,
            values: None,
        }),
        manifest_layout(
            "lifecycle-watch-value-record",
            [
                ("tag", ManifestValue::Tag("LIFECYCLE_WATCH_VALUE_RECORD")),
                ("generation", ManifestValue::U64(5)),
                ("tick", ManifestValue::U64(7)),
                ("values", ManifestValue::None),
            ],
        ),
        0,
        covered,
    );
}
