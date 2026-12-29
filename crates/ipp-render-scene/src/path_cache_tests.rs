use std::cell::Cell;

use ipp_core::{
    services::asset_management::formats::quadratic::QuadraticSegment,
    systems::plot::PlotPathGeometry,
};

use super::*;

#[derive(Default)]
struct Pages {
    has_upload: bool,
}

impl PathPages for Pages {
    type Device = Cell<u32>;
    type GlyphPages = Pages;
    type Buffer = u32;

    fn same_buffer(a: &u32, b: &u32) -> bool {
        a == b
    }

    fn rasterize(device: &Cell<u32>, passes: &[GlyphPass<'_, Self>]) -> Result<(), &'static str> {
        assert_eq!(passes.len(), 1);
        let pass = &passes[0];
        assert!(pass.clear);
        if device.get() == 3 {
            return Err("interrupted");
        }
        assert_eq!(pass.draws, [(&2, 0..1)]);
        assert_eq!(pass.instances[0].start, 7);
        assert_eq!(pass.instances[0].bounds, [-0.0625, -0.0625, 1.0625, 1.0625]);
        assert_eq!(
            pass.instances[0].clip,
            [-255., 255., -237., 237.].map(|v| v / 256.)
        );
        Ok(())
    }

    fn upload(&mut self, attempts: &Cell<u32>, records: &[[f32; 4]]) -> Option<(u32, u32)> {
        assert!(!records.is_empty());
        let next = attempts.get() + 1;
        attempts.set(next);
        self.has_upload |= next > 1;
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
    assert!(cache.asset_pages.has_upload);

    for _ in 0..180 {
        cache.next_frame();
    }
    assert!(cache.assets.is_empty());
    assert!(!cache.asset_pages.has_upload);
}

#[test]
fn path_page_retries_failed_writes_without_publishing_or_overwriting_ranges() {
    let mut page = PathPage::<usize>::default();
    let next = Cell::new(0);
    let allocate = |capacity| {
        assert_eq!(capacity, 4);
        next.set(next.get() + 1);
        Some(next.get())
    };
    let write = |page: &usize, _| Some(*page);
    let dedicated = || -> Option<usize> { panic!("all valid uploads fit in one page") };

    assert_eq!(page.append(5, 4, allocate, write, dedicated), None);
    assert_eq!(page.append(3, 4, allocate, write, dedicated), Some((1, 0)));
    assert_eq!(
        page.append(1, 4, allocate, |_, _| None::<usize>, dedicated),
        None
    );
    assert_eq!(page.append(2, 4, |_| None, write, dedicated), None);
    assert_eq!(page.append(1, 4, allocate, write, dedicated), Some((1, 3)));
    assert_eq!(page.append(1, 4, allocate, write, dedicated), Some((2, 0)));
}

#[test]
fn dedicated_path_leaves_the_current_page_available_for_the_next_glyph() {
    let mut page = PathPage::<usize>::default();
    let mut append = |count| page.append(count, usize::MAX, Some, |p, _| Some(*p), || Some(count));

    assert_eq!(append(3), Some((65536, 0)));
    assert_eq!(append(65537), Some((65537, 0)));
    assert_eq!(append(4), Some((65536, 3)));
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

    assert!(cache.plot_pages.has_upload);
    drop(plot);
    for _ in 0..60 {
        cache.next_frame();
    }
    assert!(cache.plots.is_empty());
    assert!(!cache.plot_pages.has_upload);
}

impl crate::glyph_atlas::GlyphDevice for Pages {
    type Context = Cell<u32>;
    type GlyphAtlasPage = u32;
    type Texture = u32;
    type Error = ();

    fn create(&self, _: &Cell<u32>) -> Result<u32, ()> {
        Ok(1)
    }

    fn glyph_atlas_texture(page: &u32) -> &u32 {
        page
    }

    fn error(_: &'static str) {}
}

#[test]
fn atlas_admission_needs_two_frames_of_the_same_font_glyph_and_band() {
    use crate::glyph_atlas::GlyphKey;
    use ipp_core::services::asset_management::formats::font::FontGlyph;

    let mut cache = PathCache::<Pages>::default();
    let transfers = Cell::new(1);
    let glyph = FontGlyph {
        advance: 1.,
        left_side_bearing: 0.,
        bounds: [0., 0., 1., 1.],
        contours: outline(),
    };
    let id = GlyphKey {
        font_key: FONT,
        glyph_id: 4,
        resolution_band: 16,
    };
    cache.next_frame();
    for _ in 0..3 {
        assert!(cache.glyph_image(&transfers, id, &glyph, 1).is_none());
    }
    cache
        .glyph(&transfers, FONT, id.glyph_id, &glyph.contours)
        .unwrap();
    let first = cache.glyph_statistics();
    assert_eq!((first.misses, first.pages, first.populates), (1, 0, 0));

    cache.next_frame();
    for key in [
        GlyphKey {
            font_key: AssetKey {
                generation: 2,
                ..FONT
            },
            ..id
        },
        GlyphKey {
            resolution_band: 32,
            ..id
        },
        GlyphKey {
            glyph_id: 2,
            ..id
        },
    ] {
        assert!(cache.glyph_image(&transfers, key, &glyph, 1).is_none());
    }
    let entry = cache.glyph_image(&transfers, id, &glyph, 1).unwrap().0;
    assert_eq!(entry.pixel_size, [18, 18]);
    assert!(cache.glyph_image(&transfers, id, &glyph, 1).is_some());
    cache.rasterize_glyphs(&transfers).unwrap();
    assert_eq!(transfers.get(), 2);
    cache.next_frame();
    assert_eq!(
        cache.glyph_image(&transfers, id, &glyph, 1).unwrap().0,
        entry
    );
    assert_eq!(cache.glyph_statistics().misses, 0);
    assert_eq!(transfers.get(), 2);

    for _ in 0..3 {
        cache.next_frame();
        cache.replay_glyphs();
        assert_eq!(cache.glyph_statistics().pages, 1);
    }
    cache.next_frame();
    assert_eq!(
        cache.glyph_image(&transfers, id, &glyph, 1).unwrap().0,
        entry
    );
    assert_eq!(cache.glyph_statistics().misses, 0);
    assert_eq!(transfers.get(), 2);

    cache.next_frame();
    cache.next_frame();
    assert_eq!(cache.glyph_statistics().pages, 0);
}

#[test]
fn abandoned_glyph_pass_never_publishes_unwritten_slots() {
    use ipp_core::services::asset_management::formats::font::FontGlyph;

    let mut cache = PathCache::<Pages>::default();
    let device = Cell::new(2);
    let glyph = FontGlyph {
        advance: 1.,
        left_side_bearing: 0.,
        bounds: [0., 0., 1., 1.],
        contours: outline(),
    };
    let id = GlyphKey {
        font_key: FONT,
        glyph_id: 4,
        resolution_band: 16,
    };
    cache.next_frame();
    assert!(cache.glyph_image(&device, id, &glyph, 1).is_none());
    cache
        .glyph(&device, FONT, id.glyph_id, &glyph.contours)
        .unwrap();

    cache.next_frame();
    let first = cache.glyph_image(&device, id, &glyph, 1).unwrap().0;
    assert_eq!(cache.rasterize_glyphs(&device), Err("interrupted"));

    cache.next_frame();
    let retry = cache.glyph_image(&device, id, &glyph, 1).unwrap().0;
    assert_ne!(first.uv, retry.uv);
    assert_eq!(cache.glyph_statistics().misses, 1);
    // Aborting preparation before encoding has the same retry semantics.
    cache.next_frame();
    let resumed = cache.glyph_image(&device, id, &glyph, 1).unwrap().0;
    assert_ne!(retry.uv, resumed.uv);
    assert_eq!(cache.glyph_statistics().misses, 1);
}
