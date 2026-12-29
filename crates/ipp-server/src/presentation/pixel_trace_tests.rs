use super::*;
use ipp_core::WorldViewport;
use ipp_protocol::{
    host::presentation::{
        PresentationIdentity, PresentationSurface, PresentationView, RootBinding,
    },
    references::{OutputReference, WorldReference},
};

fn presented() -> PresentedFrame {
    PresentedFrame {
        view: PresentationView {
            surface: PresentationSurface {
                id: 5,
                context: 6,
                max_width: 256,
                max_height: 256,
            },
            selection: 9,
            binding: RootBinding {
                output: OutputReference::canvas(WorldReference {
                    id: 8,
                    incarnation: 4,
                }),
                generation: PresentationIdentity {
                    host: 13,
                    serial: 2,
                },
                viewport: WorldViewport {
                    width: 40,
                    height: 80,
                    device_pixel_ratio: 2.0,
                },
            },
        },
        sequence: 17,
        publication: PresentationIdentity {
            host: 13,
            serial: 23,
        },
        draw_calls: 2,
        triangles: 4,
        failed_draw_calls: 0,
        sources: Vec::new(),
    }
}

fn with_trace(test: impl FnOnce(&mut PixelTrace)) -> String {
    let path = std::env::temp_dir().join(format!(
        "ipp-pixel-{}-{}.csv",
        std::process::id(),
        timestamp()
    ));
    let mut trace = PixelTrace {
        file: File::create_new(&path).unwrap(),
        position: [24, 6],
        remaining: 2,
    };
    test(&mut trace);
    drop(trace);
    let csv = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    csv
}

#[test]
fn opposite_read_origins_share_signature_and_use_the_observed_frame_stamp() {
    let csv = with_trace(|trace| {
        let mut frame = presented();
        trace.observe(&frame, PixelOrigin::TopLeft, |origin, size, pixels| {
            assert_eq!(origin, [24, 6]);
            assert_eq!(size, [16, 16]);
            for (index, row) in pixels.as_chunks_mut::<64>().0.iter_mut().enumerate() {
                row.fill(index as u8);
            }
            Ok::<_, ()>(())
        });

        frame.sequence = 21;
        frame.publication.serial = 25;
        trace.observe(&frame, PixelOrigin::BottomLeft, |origin, size, pixels| {
            assert_eq!(origin, [24, 58]);
            assert_eq!(size, [16, 16]);
            for (index, row) in pixels.as_chunks_mut::<64>().0.iter_mut().rev().enumerate() {
                row.fill(index as u8);
            }
            Ok::<_, ()>(())
        });

        trace.observe::<()>(&frame, PixelOrigin::TopLeft, |_, _, _| {
            panic!("over budget")
        });
    });

    let rows: Vec<Vec<u64>> = csv
        .lines()
        .map(|line| line.split(',').map(|word| word.parse().unwrap()).collect())
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(&rows[0][..4], &[9, 17, 13, 23]);
    assert_eq!(&rows[1][..4], &[9, 21, 13, 25]);
    for row in &rows {
        assert_eq!(row.len(), 7);
        assert!(row[4] <= row[5]);
    }
    assert_eq!(rows[0][6], rows[1][6]);
}

#[test]
fn viewport_changes_skip_outside_samples_and_readback_failure_stops_recording() {
    let csv = with_trace(|trace| {
        let mut frame = presented();
        frame.view.binding.viewport.height = 21;
        trace.observe::<()>(&frame, PixelOrigin::BottomLeft, |_, _, _| panic!("outside"));
        assert_eq!(trace.remaining, 2);

        frame.view.binding.viewport.height = 22;
        trace.observe(&frame, PixelOrigin::TopLeft, |_, _, _| Err(()));
        assert_eq!(trace.remaining, 0);
        trace.observe::<()>(&frame, PixelOrigin::TopLeft, |_, _, _| {
            panic!("after error")
        });
    });
    assert!(csv.is_empty());
}
