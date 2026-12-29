use super::*;

#[test]
fn calibrated_durations_reject_stale_and_invalid_samples() {
    let start = Clocks {
        cpu: 100,
        gpu: 10,
    };
    let end = Clocks {
        cpu: 700,
        gpu: 210,
    };
    assert_eq!(start.elapsed(end, 30, 50), Some(60));
    for (first, last) in [
        (0, 40),
        (9, 20),
        (35, 29),
        (40, 40),
        (10, 211),
        (30, COUNTER_ERROR),
    ] {
        assert_eq!(start.elapsed(end, first, last), None);
    }
    assert_eq!(start.elapsed(start, 30, 50), None);
    assert_eq!(end.elapsed(start, 30, 50), None);
}

#[test]
fn sampling_modes_resolve_only_requested_and_supported_intervals() {
    objc2::rc::autoreleasepool(|_| {
        let device = Device::new().unwrap();
        assert!(device.resize(128, 96));
        let target = device.target([64, 64], false).unwrap();
        let passes = device.gpu_timing(false, true).enabled().1;
        for (frame_requested, pass_requested) in
            [(false, false), (true, false), (true, true), (false, true)]
        {
            let config = device.gpu_timing(frame_requested, pass_requested);
            let enabled = (
                frame_requested && Device::gpu_timing_available(),
                pass_requested && passes,
            );
            assert_eq!(config.enabled(), enabled);

            for _ in 0..2 {
                let mut frame = device.frame().unwrap();
                frame.enable_gpu_timing(&config);
                let vertices =
                    [[-1., 1.], [1., 1.], [-1., -1.], [1., -1.]].map(|[x, y]| CanvasVertex {
                        clip: [x, y, 0., 1.],
                        local: [x + 1., 1. - y],
                        ..bytemuck::Zeroable::zeroed()
                    });
                let paint = CanvasPaint {
                    tint: [1., 0., 0., 1.],
                    clip: [0., 0., 2., 2.],
                    ..Default::default()
                };

                for target in [Some(&target), None] {
                    assert!(frame.pass(target, [0., 1., 0., 1.], None, None));
                    assert!(frame.canvas(
                        &vertices,
                        &paint,
                        None,
                        None,
                        CanvasCoverage {
                            analytic: None,
                            depth_test: false,
                            plot: false,
                            layer_owner: 0,
                        }
                    ));
                }
                let work = frame.finish(None).unwrap().gpu;
                assert_eq!(work.elapsed_ns.is_some(), enabled.0);
                assert_eq!(work.dropped, 0);
                assert_eq!(
                    work.passes.len(),
                    if enabled.1 {
                        2
                    } else {
                        0
                    }
                );
                for report in work.passes {
                    assert_eq!(report.scope, MetalGpuScope::Canvas);
                    assert!(report.duration_ns.is_some_and(|ns| ns > 0));
                }
            }
        }
    });
}

#[test]
fn missing_counter_slots_drop_new_passes_without_overwriting_earlier_samples() {
    objc2::rc::autoreleasepool(|_| {
        let device = Device::new().unwrap();
        let mut frame = FrameTiming {
            capture: device.gpu_timing(false, true),
            ..Default::default()
        };
        if !frame.enabled() {
            return;
        }

        for _ in 0..MAX_PASSES {
            let pass = MTLRenderPassDescriptor::new();
            frame.attach(&pass, MetalGpuScope::Camera);
        }
        let pass = MTLRenderPassDescriptor::new();
        frame.attach(&pass, MetalGpuScope::PathMask);
        assert_eq!(frame.results.dropped, 1);
        assert_eq!(frame.results.passes.len(), MAX_PASSES);
        assert!(
            frame
                .results
                .passes
                .iter()
                .all(|p| p.scope == MetalGpuScope::Camera)
        );
    });
}
