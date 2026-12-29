use super::*;

#[test]
fn bounded_records_keep_context_and_generation_at_issue() {
    let mut capture = FrameGpuCapture::new(
        7,
        11,
        ProfileGpuSampling::Frame,
        ProfileGpuCapability::Timestamps,
    );
    assert!(!capture.matches(6));
    capture.record(1, 21, ProfileGpuAvailability::ContextLost);
    for id in 0..MAX_RECORDS as u64 {
        capture.record(
            2,
            22 + id,
            ProfileGpuAvailability::Available {
                duration_ns: id + 3,
            },
        );
    }

    let result = capture.finish(7);
    assert_eq!(result.records.len(), MAX_RECORDS);
    assert_eq!(result.dropped_records, 1);
    assert_eq!(result.availability, ProfileGpuAvailability::Stopped);
    assert_eq!(result.records[0].context, 1);
    assert_eq!(
        result.records[0].availability,
        ProfileGpuAvailability::ContextLost
    );
    let frame = &result.records[1];
    assert_eq!(
        (frame.capture, frame.host, frame.context, frame.frame),
        (7, 11, 2, 22)
    );
    assert_eq!(
        frame.availability,
        ProfileGpuAvailability::Available {
            duration_ns: 3
        }
    );
}

#[test]
fn elapsed_queries_do_not_support_nested_intervals() {
    let mut capture = FrameGpuCapture::new(
        8,
        11,
        ProfileGpuSampling::All,
        ProfileGpuCapability::Elapsed,
    );
    capture.record(
        1,
        1,
        ProfileGpuAvailability::Available {
            duration_ns: 99,
        },
    );

    let result = capture.finish(8);
    assert_eq!(result.capability, ProfileGpuCapability::Unsupported);
    assert_eq!(result.availability, ProfileGpuAvailability::Unsupported);
    assert_eq!(result.sampling, ProfileGpuSampling::All);
    assert!(result.records.is_empty());
}

#[test]
fn passes_filter_frames_and_freeze_exact_surface_lifetime() {
    let mut host = ipp_core::HostRuntime::new();
    let id = host.create_world(Default::default(), &[]).unwrap();
    let world = host.world_ref(id).unwrap();
    let anchor = ipp_core::EntityId::from_bits((13 << 32) | 25);
    let mut capture = FrameGpuCapture::new(
        9,
        host.identity(),
        ProfileGpuSampling::Passes,
        ProfileGpuCapability::Timestamps,
    );
    let measured = ProfileGpuAvailability::Available {
        duration_ns: 7,
    };
    capture.record(4, 33, measured);
    capture.record_pass(
        4,
        33,
        ProfileGpuScope::Surface,
        Some(world),
        Some(anchor),
        measured,
    );
    assert!(host.destroy_world(id));

    let result = capture.finish(9);
    assert_eq!(result.records.len(), 1);
    let item = &result.records[0];
    assert_eq!(item.scope, ProfileGpuScope::Surface);
    assert_eq!(item.world.unwrap().id, id.0);
    assert_eq!(item.world.unwrap().incarnation, world.incarnation());
    assert_eq!(
        item.surface,
        Some(ProfileGpuEntity {
            slot: anchor.index(),
            generation: anchor.generation()
        })
    );
}

#[test]
fn all_keeps_frame_and_shared_camera_results_separate() {
    let mut capture = FrameGpuCapture::new(
        5,
        6,
        ProfileGpuSampling::All,
        ProfileGpuCapability::Timestamps,
    );
    capture.record(1, 7, ProfileGpuAvailability::CapacityDropped);
    capture.record_pass(
        1,
        7,
        ProfileGpuScope::Camera,
        None,
        None,
        ProfileGpuAvailability::Available {
            duration_ns: 1200,
        },
    );
    capture.drop_records(2);

    let result = capture.finish(5);
    assert_eq!(result.records.len(), 2);
    assert_eq!(result.records[0].scope, ProfileGpuScope::Frame);
    assert_eq!(result.records[1].scope, ProfileGpuScope::Camera);
    assert!(result.records[1].world.is_none() && result.records[1].surface.is_none());
    assert_eq!(result.dropped_records, 2);
}

#[test]
fn asynchronous_results_are_isolated_by_generation_context_and_frame() {
    use ProfileGpuAvailability::{Available, Disjoint, Pending, Stopped};
    let mut capture = FrameGpuCapture::new(
        12,
        33,
        ProfileGpuSampling::All,
        ProfileGpuCapability::Timestamps,
    );
    for frame in [7, 8] {
        capture.record(4, frame, Pending);
        for scope in [ProfileGpuScope::Shadow, ProfileGpuScope::Camera] {
            capture.record_pass(4, frame, scope, None, None, Pending);
        }
    }
    let duration = |duration_ns| Available {
        duration_ns,
    };
    capture.resolve_pending(11, 4, 7, Disjoint, [Disjoint; 2].into_iter());
    capture.resolve_pending(12, 3, 7, Disjoint, [Disjoint; 2].into_iter());
    capture.resolve_pending(
        12,
        4,
        8,
        duration(12),
        [duration(3), duration(10)].into_iter(),
    );
    capture.resolve_pending(12, 4, 8, Disjoint, [Disjoint; 2].into_iter());

    let result = capture.finish(12);
    assert_eq!(
        result
            .records
            .iter()
            .map(|r| r.availability)
            .collect::<Vec<_>>(),
        [
            Stopped,
            Stopped,
            Stopped,
            duration(12),
            duration(3),
            duration(10)
        ]
    );
}
