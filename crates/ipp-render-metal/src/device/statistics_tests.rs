use super::*;
use bytemuck::Zeroable;

#[test]
fn uploads_count_device_initialization_and_written_asset_ranges_once() {
    objc2::rc::autoreleasepool(|_| {
        let device = Device::new().unwrap();
        assert!(device.resize(47, 31));
        let draw = || {
            let mut frame = device.frame().unwrap();
            assert!(frame.pass(None, [0.; 4], None, None));
            let work = frame.finish(None).unwrap();
            assert!(work.readback_ms.is_none());
            work.statistics.uploaded_bytes
        };

        // Initialization uploads the 1x1 color and the column placeholder.
        let first = draw();
        let steady = draw();
        assert_eq!(first, steady + 4 + 64);
        let _texture = device.texture(2, 3, &[0; 24]).unwrap();
        let _path = device.path(&[[0.; 4]; 2]).unwrap();
        let page = device.path_page(128).unwrap();
        assert!(device.write_path(&page, 4, &[[1.; 4]; 3]));
        assert!(!device.write_path(&page, 127, &[[1.; 4]; 3]));
        assert_eq!(draw(), steady + 24 + 32 + 48);
        assert_eq!(draw(), steady);
    });
}

#[test]
fn retained_gui_batches_distinguish_inline_and_packed_replay() {
    objc2::rc::autoreleasepool(|_| {
        let device = Device::new().unwrap();
        assert!(device.resize(47, 31));
        let mut pixels = vec![0; 47 * 31 * 4];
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
        for (count, packed) in [(1, false), (24, true)] {
            let mut frame = device.frame().unwrap();
            assert!(frame.pass(None, [0.; 4], None, None));
            assert!(frame.begin_canvas_record());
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
                    }
                ));
                frame.gui_submission(true);
            }
            let (recorded, _) = frame.end_canvas_record().unwrap();
            assert_eq!(recorded.retained_gui_bytes() > 0, packed);
            let work = frame.finish(Some(&mut pixels)).unwrap();
            assert!(work.readback_ms.is_some());
            let cold = work.statistics;
            assert_eq!(cold.gui_rebuilds, count);
            assert_eq!(cold.gui_batches, 1);
            assert_eq!(cold.gui_allocations, 1);
            let expected = pixels.clone();

            let mut frame = device.frame().unwrap();
            assert!(frame.pass(None, [0.; 4], None, None));
            assert!(frame.replay_canvas(&recorded));
            let warm = frame.finish(Some(&mut pixels)).unwrap().statistics;
            assert_eq!(pixels, expected);
            assert_eq!(warm.gui_rebuilds, 0);
            assert_eq!(warm.gui_batches, 1);
            assert_eq!(warm.gui_allocations, u32::from(!packed));
            if packed {
                assert!(warm.uploaded_bytes < cold.uploaded_bytes);
            }
        }
    });
}
