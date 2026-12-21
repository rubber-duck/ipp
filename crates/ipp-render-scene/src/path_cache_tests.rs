use std::cell::Cell;

use ipp_core::{
    services::asset_management::formats::quadratic::QuadraticSegment,
    systems::plot::PlotPathGeometry,
};

use super::*;

#[derive(Default)]
struct Pages;

impl PathPages for Pages {
    type Device = Cell<u32>;
    type Buffer = u32;

    fn upload(&mut self, attempts: &Cell<u32>, records: &[[f32; 4]]) -> Option<(u32, u32)> {
        assert!(!records.is_empty());
        let next = attempts.get() + 1;
        attempts.set(next);
        (next > 1).then_some((next, 7))
    }
}

const FONT: AssetKey = AssetKey {
    slot: 1,
    generation: 1,
};

fn outline() -> Vec<QuadraticContour> {
    vec![QuadraticContour {
        start: [0., 0.],
        segments: [[1., 0.], [1., 1.]]
            .map(|to| QuadraticSegment::Line {
                to,
            })
            .into(),
    }]
}

#[test]
fn failed_upload_is_retried_and_successful_binding_is_retained() {
    let mut cache = PathCache::<Pages>::default();
    let attempts = Cell::new(0);
    let contours = outline();
    assert!(matches!(
        cache.glyph(&attempts, FONT, 3, &contours),
        Err(PathError::Upload)
    ));
    assert!(cache.assets.is_empty());

    for _ in 0..180 {
        cache.next_frame();
        let path = cache.glyph(&attempts, FONT, 3, &contours).unwrap().unwrap();
        assert_eq!((path.buffer, path.start), (2, 7));
    }
    assert_eq!(attempts.get(), 2);

    for _ in 0..180 {
        cache.next_frame();
    }
    assert!(cache.assets.is_empty());
}

#[test]
fn empty_glyph_is_a_cached_no_op_and_asset_generation_fences_layer_reuse() {
    let mut cache = PathCache::<Pages>::default();
    let attempts = Cell::new(0);
    assert!(cache.glyph(&attempts, FONT, 0, &[]).unwrap().is_none());
    assert_eq!(cache.assets.len(), 1);
    assert_eq!(attempts.get(), 0);

    let drawing = AssetKey {
        generation: 2,
        ..FONT
    };
    let layer = DrawingLayer {
        contours: outline(),
        color: [255; 4],
        fill_rule: FillRule::EvenOdd,
    };
    assert!(matches!(
        cache.drawing(&attempts, drawing, 0, &layer),
        Err(PathError::Upload)
    ));

    let path = cache
        .drawing(&attempts, drawing, 0, &layer)
        .unwrap()
        .unwrap();
    assert_eq!(path.mode, 4.);
    assert_eq!(cache.assets.len(), 2);
}

#[test]
fn plot_upload_retries_and_cache_releases_dropped_publications() {
    let mut cache = PathCache::<Pages>::default();
    let attempts = Cell::new(0);
    let plot = Arc::new(PlotPath {
        bounds: [0., 0., 1., 1.],
        geometry: PlotPathGeometry::Fill([[[0., 0.], [1., 0.], [1., 1.]]].into()),
        fill_rule: FillRule::NonZero,
    });

    assert!(matches!(
        cache.plot(&attempts, &plot),
        Err(PathError::Upload)
    ));
    assert!(cache.plots.is_empty());
    assert_eq!(cache.plot(&attempts, &plot).unwrap().unwrap().buffer, 2);
    assert_eq!(cache.plot(&attempts, &plot).unwrap().unwrap().buffer, 2);
    assert_eq!(Arc::strong_count(&plot), 1);

    drop(plot);
    for _ in 0..60 {
        cache.next_frame();
    }
    assert!(cache.plots.is_empty());
}
