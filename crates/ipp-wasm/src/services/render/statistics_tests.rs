use super::*;

/// Every named word, in layout order, as the worker reader names it.
const NAMED_WORDS: [(&str, usize); RECORD_WORDS] = [
    ("flags", FLAGS),
    ("uploadedBytes", UPLOADED_BYTES),
    ("totalUploadedBytesLow", TOTAL_UPLOADED_BYTES_LOW),
    ("unshadowedLights", UNSHADOWED_LIGHTS),
    ("shadowDrawCalls", SHADOW_DRAW_CALLS),
    ("shadowResidentBytes", SHADOW_RESIDENT_BYTES),
    ("guiBatches", GUI_BATCHES),
    ("guiRebuilds", GUI_REBUILDS),
    ("guiAllocations", GUI_ALLOCATIONS),
    ("guiResidentBytes", GUI_RESIDENT_BYTES),
    ("glyphMisses", GLYPH_MISSES),
    ("glyphPopulates", GLYPH_POPULATES),
    ("glyphPopulationFailures", GLYPH_POPULATION_FAILURES),
    ("glyphPageRetirements", GLYPH_PAGE_RETIREMENTS),
    ("glyphPages", GLYPH_PAGES),
    ("glyphResidentBytes", GLYPH_RESIDENT_BYTES),
    ("totalGuiRebuilds", TOTAL_GUI_REBUILDS),
    ("totalGuiAllocations", TOTAL_GUI_ALLOCATIONS),
    ("totalGlyphMisses", TOTAL_GLYPH_MISSES),
    ("totalGlyphPopulates", TOTAL_GLYPH_POPULATES),
    (
        "totalGlyphPopulationFailures",
        TOTAL_GLYPH_POPULATION_FAILURES,
    ),
    ("totalGlyphPageRetirements", TOTAL_GLYPH_PAGE_RETIREMENTS),
    ("analyticGlyphResidentBytes", ANALYTIC_GLYPH_RESIDENT_BYTES),
    ("surfaceCacheRepaints", SURFACE_CACHE_REPAINTS),
    ("surfaceCacheReuses", SURFACE_CACHE_REUSES),
    ("surfaceCacheDirect", SURFACE_CACHE_DIRECT),
    ("surfaceCacheFallbacks", SURFACE_CACHE_FALLBACKS),
    ("surfaceCacheAnimated", SURFACE_CACHE_ANIMATED),
    ("surfaceCacheAllocations", SURFACE_CACHE_ALLOCATIONS),
    ("surfaceCacheEntries", SURFACE_CACHE_ENTRIES),
    ("surfaceCacheResidentBytes", SURFACE_CACHE_RESIDENT_BYTES),
    ("totalSurfaceCacheRepaints", TOTAL_SURFACE_CACHE_REPAINTS),
    ("totalSurfaceCacheReuses", TOTAL_SURFACE_CACHE_REUSES),
    ("totalSurfaceCacheDirect", TOTAL_SURFACE_CACHE_DIRECT),
    ("totalSurfaceCacheFallbacks", TOTAL_SURFACE_CACHE_FALLBACKS),
    (
        "totalSurfaceCacheAllocations",
        TOTAL_SURFACE_CACHE_ALLOCATIONS,
    ),
    ("guiLayoutReflows", GUI_LAYOUT_REFLOWS),
    ("guiTextMeasurements", GUI_TEXT_MEASUREMENTS),
    ("totalGuiLayoutReflows", TOTAL_GUI_LAYOUT_REFLOWS),
    ("totalGuiTextMeasurements", TOTAL_GUI_TEXT_MEASUREMENTS),
    ("guiHashes", GUI_HASHES),
    ("totalGuiHashes", TOTAL_GUI_HASHES),
    (
        "surfaceCachePartialRepaints",
        SURFACE_CACHE_PARTIAL_REPAINTS,
    ),
    ("surfaceCacheRepaintPixels", SURFACE_CACHE_REPAINT_PIXELS),
    ("surfaceCacheFullPixels", SURFACE_CACHE_FULL_PIXELS),
    (
        "totalSurfaceCachePartialRepaints",
        TOTAL_SURFACE_CACHE_PARTIAL_REPAINTS,
    ),
    (
        "totalSurfaceCacheRepaintPixels",
        TOTAL_SURFACE_CACHE_REPAINT_PIXELS,
    ),
    (
        "totalSurfaceCacheFullPixels",
        TOTAL_SURFACE_CACHE_FULL_PIXELS,
    ),
    ("totalUploadedBytesHigh", TOTAL_UPLOADED_BYTES_HIGH),
];

#[test]
fn layout_covers_every_word_once() {
    for (index, (_, word)) in NAMED_WORDS.iter().enumerate() {
        assert_eq!(*word, index, "words are dense and ordered");
    }
}

#[test]
fn worker_reader_mirrors_the_layout() {
    let reader = include_str!("../../../../../packages/ipp-client/src/render-worker.ts");
    let start = reader
        .find("const RECORD = {")
        .expect("worker record layout");
    let end = start + reader[start..].find("} as const;").expect("layout end");
    let entries: Vec<(&str, usize)> = reader[start..end]
        .lines()
        .skip(1)
        .filter_map(|line| {
            let (name, offset) = line.trim().trim_end_matches(',').split_once(": ")?;
            Some((name, offset.parse().ok()?))
        })
        .collect();

    assert_eq!(entries, NAMED_WORDS);
    assert!(reader.contains(&format!("const RECORD_WORDS = {RECORD_WORDS};")));
    assert!(reader.contains(&format!(
        "const SURFACE_CACHE_RECORD_WORDS = {SURFACE_CACHE_RECORD_WORDS};"
    )));
}

#[test]
fn totals_accumulate_every_completed_render() {
    let mut record = RenderStatisticsRecord::new();
    let first = RenderStatistics {
        uploaded_bytes: 40,
        unshadowed_lights: 2,
        ..Default::default()
    };
    let second = RenderStatistics {
        uploaded_bytes: 2,
        ..Default::default()
    };
    record.accumulate(WorldId(1), &first);
    record.accumulate(WorldId(1), &second);

    let words = record.fill(&second);

    assert_eq!(words[UPLOADED_BYTES], 2);
    assert_eq!(words[TOTAL_UPLOADED_BYTES_LOW], 42);
    assert_eq!(words[UNSHADOWED_LIGHTS], 0);
    assert_eq!(words[FLAGS], 0);
}

#[test]
fn upload_totals_carry_across_words_while_single_word_totals_saturate() {
    let mut record = RenderStatisticsRecord::new();
    let large = RenderStatistics {
        uploaded_bytes: u32::MAX,
        gui_rebuilds: u32::MAX,
        ..Default::default()
    };
    record.accumulate(WorldId(1), &large);
    record.accumulate(WorldId(1), &large);

    let words = record.fill(&large);
    assert_eq!(words[TOTAL_UPLOADED_BYTES_LOW], u32::MAX - 1);
    assert_eq!(words[TOTAL_UPLOADED_BYTES_HIGH], 1);
    assert_eq!(words[TOTAL_GUI_REBUILDS], u32::MAX);
}

#[test]
fn upload_total_saturates_at_the_largest_safe_javascript_integer() {
    let mut record = RenderStatisticsRecord::new();
    record.total_uploaded_bytes = MAX_SAFE_INTEGER - 1;
    let frame = RenderStatistics {
        uploaded_bytes: 5,
        ..Default::default()
    };
    record.accumulate(WorldId(1), &frame);

    let words = record.fill(&frame);
    assert_eq!(words[TOTAL_UPLOADED_BYTES_LOW], u32::MAX);
    assert_eq!(words[TOTAL_UPLOADED_BYTES_HIGH], 0x1f_ffff);
}

#[test]
fn layout_words_require_a_supported_host_sample() {
    let mut record = RenderStatisticsRecord::new();
    let statistics = RenderStatistics::default();
    assert_eq!(record.fill(&statistics)[FLAGS] & FLAG_LAYOUT, 0);
    record.layout = Some([1, 2, 7, u32::MAX]);

    let words = record.fill(&statistics);
    assert_ne!(words[FLAGS] & FLAG_LAYOUT, 0);

    assert_eq!(words[GUI_LAYOUT_REFLOWS], 1);
    assert_eq!(words[GUI_TEXT_MEASUREMENTS], 2);
    assert_eq!(words[TOTAL_GUI_LAYOUT_REFLOWS], 7);
    assert_eq!(words[TOTAL_GUI_TEXT_MEASUREMENTS], u32::MAX);

    record.layout = None;
    assert_eq!(record.fill(&statistics)[FLAGS] & FLAG_LAYOUT, 0);
}

#[test]
fn host_layout_membership_and_words_share_the_same_sample() {
    let mut record = RenderStatisticsRecord::new();
    assert_eq!(record.layout_json(), "null");
    assert_eq!(record.layout_json_len(), 4);

    let mut host = ipp_core::HostRuntime::new();
    let identity = host
        .create_world(
            Default::default(),
            &[
                ipp_core::systems::canvas::CanvasSystem::ID,
                ipp_core::systems::gui::GuiSystem::ID,
                ipp_core::systems::gui::GuiLayoutSystem::ID,
            ],
        )
        .unwrap();
    let world = host.world_ref(identity).unwrap();
    let frame = host.frame(0.01).unwrap();
    record.record_frame(&mut host, &frame);

    assert_ne!(
        record.fill(&RenderStatistics::default())[FLAGS] & FLAG_LAYOUT,
        0
    );
    let json = record.layout_json();
    assert!(json.contains("\"scope\":\"host\""));
    assert!(json.contains("\"complete\":true"));
    assert!(json.contains(&format!(
        "\"world\":{{\"id\":\"{}\",\"incarnation\":\"{}\"}}",
        identity.0,
        world.incarnation()
    )));
    let length = json.len();
    assert_eq!(record.layout_json_len(), length);
}

#[test]
fn surface_records_follow_the_last_draw_and_detach() {
    use ipp_core::systems::render::statistics::SurfaceCachePresentation;

    let mut record = RenderStatisticsRecord::new();
    let frame = RenderStatistics::default();
    record.accumulate(WorldId(7), &frame);
    let words = record.surface_cache_records(|world, diagnostics| {
        assert_eq!(world, WorldId(7));
        diagnostics.push(SurfaceCacheDiagnostic {
            entity: ipp_core::EntityId::from_bits(0x0000_0002_0000_0003),
            presentation: SurfaceCachePresentation::Culled,
            band: 1,
            size: [10, 20],
            capacity: [16, 32],
            repaints: 8,
            reuses: 9,
            painted_at: 1.1256,
            resident_bytes: 2048,
        });
    });

    assert_eq!(words, &[3, 2, 4, 1, 10, 20, 8, 9, 1126, 2048, 16, 32]);
    assert_eq!(record.surface_record_words(), SURFACE_CACHE_RECORD_WORDS);

    record.accumulate(WorldId(9), &frame);
    let empty = record.surface_cache_records(|world, diagnostics| {
        assert_eq!(world, WorldId(9));
        assert!(diagnostics.is_empty());
    });
    assert!(empty.is_empty());

    record.detach();
    assert!(
        record
            .surface_cache_records(|_, _| unreachable!())
            .is_empty()
    );
    assert_eq!(record.surface_record_words(), 0);
}
