use super::*;

#[test]
fn request_only_available_timestamp_features() {
    let query = wgpu::Features::TIMESTAMP_QUERY;
    let encoder = wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
    let unrelated = wgpu::Features::FLOAT32_FILTERABLE;
    assert_eq!(features(encoder | unrelated), wgpu::Features::empty());
    assert_eq!(features(query | unrelated), query);
    assert_eq!(features(query | encoder | unrelated), query | encoder);
}

#[test]
fn frame_duration_covers_all_overlapping_passes_once() {
    assert_eq!(
        interval(&[100, 130, 120, 140, 132, 135], 2.5),
        GpuFrameTime::Available(100)
    );
    // Subtract in the integer domain before scaling high-precision counters.
    assert_eq!(
        interval(&[u64::MAX - 44, u64::MAX - 4], 0.5),
        GpuFrameTime::Available(20)
    );
}

#[test]
fn incomplete_or_invalid_timing_has_no_numeric_duration() {
    for ticks in [&[][..], &[10], &[1, 2, 3]] {
        assert_eq!(interval(ticks, 1.), GpuFrameTime::Unavailable);
    }
    for period in [0., f32::NAN, -1.] {
        assert_eq!(interval(&[1, 2], period), GpuFrameTime::Unavailable);
    }
    for ticks in [
        [1, 2, 0, 3],
        [1, 2, 4, 3],
        [1, 2, 3, 3],
        [1, 2, 3, u64::MAX],
    ] {
        assert_eq!(interval(&ticks, 1.), GpuFrameTime::Disjoint);
    }
}

#[test]
fn encoder_boundaries_are_independent_of_passes() {
    let mut times = GpuTimings {
        passes: vec![
            (GpuPass::PathMask, GpuFrameTime::Unavailable),
            (GpuPass::Camera, GpuFrameTime::Unavailable),
        ],
        ..Default::default()
    };
    times.complete(&[50, 60, 75, 70, 120, 130], 2., true);

    assert_eq!(times.frame, GpuFrameTime::Available(160));
    assert_eq!(
        times.passes,
        [
            (GpuPass::PathMask, GpuFrameTime::Available(30)),
            (GpuPass::Camera, GpuFrameTime::Available(100)),
        ]
    );
}

#[test]
fn missing_pass_endpoint_does_not_invalidate_other_scopes() {
    let mut times = GpuTimings {
        passes: vec![
            (GpuPass::Shadow, GpuFrameTime::Unavailable),
            (GpuPass::Camera, GpuFrameTime::Unavailable),
        ],
        ..Default::default()
    };
    times.complete(&[60, u64::MAX, 70, 120], 1., false);

    assert_eq!(times.frame, GpuFrameTime::Disjoint);
    assert_eq!(times.passes[0].1, GpuFrameTime::Disjoint);
    assert_eq!(times.passes[1].1, GpuFrameTime::Available(50));
}

#[test]
fn partial_measurement_never_becomes_a_complete_frame() {
    let mut times = GpuTimings {
        frame: GpuFrameTime::CapacityDropped,
        passes: vec![(GpuPass::Camera, GpuFrameTime::Unavailable)],
        dropped_passes: 1,
    };
    times.complete(&[55, 75], 1., false);

    assert_eq!(times.frame, GpuFrameTime::CapacityDropped);
    assert_eq!(times.passes[0].1, GpuFrameTime::Available(20));
}

#[test]
fn fused_camera_stays_shared_even_when_compositing_cached_images() {
    let mut scope = GpuPass::Camera;
    scope.cached();
    assert_eq!(scope, GpuPass::Camera);

    let mut host = ipp_core::HostRuntime::new();
    let id = host.create_world(Default::default(), &[]).unwrap();
    let world = host.world_ref(id).unwrap();
    let anchor = EntityId::from_bits((42 << 32) | 3);
    let mut scope = GpuPass::Surface(world, anchor);
    scope.cached();
    assert_eq!(scope, GpuPass::Composite(world, anchor));
}
