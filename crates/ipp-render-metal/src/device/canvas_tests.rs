use super::*;
use bytemuck::Zeroable;

fn paint(frame: &mut Frame, count: usize) {
    let vertices = [[-1., 1.], [1., 1.], [-1., -1.], [1., -1.]].map(|[x, y]| CanvasVertex {
        clip: [x, y, 0., 1.],
        local: [x + 1., 1. - y],
        ..CanvasVertex::zeroed()
    });
    let paint = CanvasPaint {
        tint: [1., 0., 0., 1.],
        clip: [0., 0., 2., 2.],
        ..Default::default()
    };

    for _ in 0..count {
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
            },
        ));
    }
}

#[test]
fn frame_arrays_survive_pass_switches_and_stay_out_of_recordings() {
    objc2::rc::autoreleasepool(|_| {
        let device = Device::new().unwrap();
        assert!(device.resize(32, 32));
        let mut frame = device.frame().unwrap();
        assert!(frame.pass(None, [0.; 4], None, None));
        paint(&mut frame, 64);
        frame.canvas_vertices.push(CanvasVertex::zeroed());
        let vertices = frame.batch.stage.vertices.as_ptr();
        let paints = frame.batch.stage.paints.as_ptr();
        let bindings = frame.batch.stage.bindings.as_ptr();
        let triangles = frame.canvas_vertices.as_ptr();
        frame.finish(None).unwrap();

        // The previous submission may still be in flight.
        let mut frame = device.frame().unwrap();
        assert!(frame.batch.stage.vertices.is_empty());
        assert!(frame.batch.stage.paints.is_empty());
        assert!(frame.batch.stage.bindings.is_empty());
        assert!(frame.canvas_vertices.is_empty());
        assert_eq!(frame.canvas_vertices.as_ptr(), triangles);
        assert!(frame.pass(None, [0.; 4], None, None));

        for count in [1, 64] {
            assert!(frame.begin_canvas_record());
            paint(&mut frame, count);
            let (recording, _) = frame.end_canvas_record().unwrap();
            assert!(frame.replay_canvas(&recording));
            paint(&mut frame, 64);
            assert_eq!(frame.batch.stage.vertices.as_ptr(), vertices);
            assert_eq!(frame.batch.stage.paints.as_ptr(), paints);
            assert_eq!(frame.batch.stage.bindings.as_ptr(), bindings);
            assert!(frame.pass(None, [0.; 4], None, None));
        }
        frame.finish(None).unwrap();
    });
}

#[test]
fn idle_limit_counts_all_streams_even_after_a_flush() {
    let mut batch = Batch::default();
    let half = CanvasScratch::MAX_BYTES / 2;
    batch.stage.parameters = Vec::with_capacity(half / size_of::<[f32; 4]>());
    batch.stage.paints = Vec::with_capacity(half / size_of::<CanvasPaint>() + 1);
    batch.reset();

    let (batch, vertices) = CanvasScratch::finish(batch, Vec::new()).begin();
    assert_eq!(batch.stage.paints.capacity(), 0);
    assert_eq!(batch.stage.parameters.capacity(), 0);
    assert_eq!(vertices.capacity(), 0);

    let huge = Vec::with_capacity(CanvasScratch::MAX_BYTES / size_of::<CanvasVertex>() + 1);
    let (_, vertices) = CanvasScratch::finish(batch, huge).begin();
    assert_eq!(vertices.capacity(), 0);
}
