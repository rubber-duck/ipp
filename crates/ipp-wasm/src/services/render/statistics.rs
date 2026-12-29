//! The packed statistics record of render builds.
//!
//! One export returns the whole record, so a capture reads every counter with
//! a single call instead of one export per counter. The worker mirrors the
//! layout in `packages/ipp-client/src/render-worker.ts` (`RECORD`).
//!
//! The record is [`RECORD_WORDS`] little-endian `u32` words at fixed offsets.
//! Word [`FLAGS`] carries [`FLAG_LAYOUT`]. Per-frame words describe the last
//! completed render. `TOTAL_*` words accumulate that counter over every
//! completed render of this presentation service and saturate; readers compare
//! two captures to measure work between them. The cumulative upload byte count
//! spans two words (low at 2, high at 48) and saturates at JavaScript's largest
//! exact safe integer. Other totals saturate at the maximum of one word.
//!
//! GUI layout words describe actual ordinary-layout work across the Host,
//! including non-presented Worlds. FLAG_LAYOUT distinguishes available samples
//! from zero-filled storage. The separate membership record retains World
//! lifetimes, evaluation/gate status and retired work independently of draws.

use ipp_core::WorldId;
use ipp_core::systems::render::statistics::{RenderStatistics, SurfaceCacheDiagnostic};

pub(crate) const GLYPH_MISSES: usize = 10;
pub(crate) const GLYPH_POPULATES: usize = 11;
pub(crate) const GLYPH_POPULATION_FAILURES: usize = 12;
pub(crate) const GLYPH_PAGE_RETIREMENTS: usize = 13;
pub(crate) const GLYPH_PAGES: usize = 14;
pub(crate) const GLYPH_RESIDENT_BYTES: usize = 15;
pub(crate) const TOTAL_GLYPH_MISSES: usize = 18;
pub(crate) const TOTAL_GLYPH_POPULATES: usize = 19;
pub(crate) const TOTAL_GLYPH_POPULATION_FAILURES: usize = 20;
pub(crate) const TOTAL_GLYPH_PAGE_RETIREMENTS: usize = 21;
pub(crate) const FLAGS: usize = 0;
pub(crate) const GUI_LAYOUT_REFLOWS: usize = 36;
pub(crate) const GUI_TEXT_MEASUREMENTS: usize = 37;
pub(crate) const TOTAL_GUI_LAYOUT_REFLOWS: usize = 38;
pub(crate) const TOTAL_GUI_TEXT_MEASUREMENTS: usize = 39;

use render_words::*;

mod render_words {
    pub(super) const UPLOADED_BYTES: usize = 1;
    pub(super) const TOTAL_UPLOADED_BYTES_LOW: usize = 2;
    pub(super) const UNSHADOWED_LIGHTS: usize = 3;
    pub(super) const SHADOW_DRAW_CALLS: usize = 4;
    pub(super) const SHADOW_RESIDENT_BYTES: usize = 5;
    pub(super) const GUI_BATCHES: usize = 6;
    pub(super) const GUI_REBUILDS: usize = 7;
    pub(super) const GUI_ALLOCATIONS: usize = 8;
    pub(super) const GUI_RESIDENT_BYTES: usize = 9;
    pub(super) const TOTAL_GUI_REBUILDS: usize = 16;
    pub(super) const TOTAL_GUI_ALLOCATIONS: usize = 17;
    pub(super) const ANALYTIC_GLYPH_RESIDENT_BYTES: usize = 22;
    pub(super) const SURFACE_CACHE_REPAINTS: usize = 23;
    pub(super) const SURFACE_CACHE_REUSES: usize = 24;
    pub(super) const SURFACE_CACHE_DIRECT: usize = 25;
    pub(super) const SURFACE_CACHE_FALLBACKS: usize = 26;
    pub(super) const SURFACE_CACHE_ANIMATED: usize = 27;
    pub(super) const SURFACE_CACHE_ALLOCATIONS: usize = 28;
    pub(super) const SURFACE_CACHE_ENTRIES: usize = 29;
    pub(super) const SURFACE_CACHE_RESIDENT_BYTES: usize = 30;
    pub(super) const TOTAL_SURFACE_CACHE_REPAINTS: usize = 31;
    pub(super) const TOTAL_SURFACE_CACHE_REUSES: usize = 32;
    pub(super) const TOTAL_SURFACE_CACHE_DIRECT: usize = 33;
    pub(super) const TOTAL_SURFACE_CACHE_FALLBACKS: usize = 34;
    pub(super) const TOTAL_SURFACE_CACHE_ALLOCATIONS: usize = 35;
    pub(super) const GUI_HASHES: usize = 40;
    pub(super) const TOTAL_GUI_HASHES: usize = 41;
    pub(super) const SURFACE_CACHE_PARTIAL_REPAINTS: usize = 42;
    pub(super) const SURFACE_CACHE_REPAINT_PIXELS: usize = 43;
    pub(super) const SURFACE_CACHE_FULL_PIXELS: usize = 44;
    pub(super) const TOTAL_SURFACE_CACHE_PARTIAL_REPAINTS: usize = 45;
    pub(super) const TOTAL_SURFACE_CACHE_REPAINT_PIXELS: usize = 46;
    pub(super) const TOTAL_SURFACE_CACHE_FULL_PIXELS: usize = 47;
    pub(super) const TOTAL_UPLOADED_BYTES_HIGH: usize = 48;
}

/// Words in the record.
pub(crate) const RECORD_WORDS: usize = 49;

const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

pub(crate) const FLAG_LAYOUT: u32 = 1;

/// Per-frame counters the record also accumulates.
const ACCUMULATED: [(usize, usize); 15] = [
    (GUI_REBUILDS, TOTAL_GUI_REBUILDS),
    (GUI_HASHES, TOTAL_GUI_HASHES),
    (GUI_ALLOCATIONS, TOTAL_GUI_ALLOCATIONS),
    (GLYPH_MISSES, TOTAL_GLYPH_MISSES),
    (GLYPH_POPULATES, TOTAL_GLYPH_POPULATES),
    (GLYPH_POPULATION_FAILURES, TOTAL_GLYPH_POPULATION_FAILURES),
    (GLYPH_PAGE_RETIREMENTS, TOTAL_GLYPH_PAGE_RETIREMENTS),
    (SURFACE_CACHE_REPAINTS, TOTAL_SURFACE_CACHE_REPAINTS),
    (SURFACE_CACHE_REUSES, TOTAL_SURFACE_CACHE_REUSES),
    (SURFACE_CACHE_DIRECT, TOTAL_SURFACE_CACHE_DIRECT),
    (SURFACE_CACHE_FALLBACKS, TOTAL_SURFACE_CACHE_FALLBACKS),
    (SURFACE_CACHE_ALLOCATIONS, TOTAL_SURFACE_CACHE_ALLOCATIONS),
    (
        SURFACE_CACHE_PARTIAL_REPAINTS,
        TOTAL_SURFACE_CACHE_PARTIAL_REPAINTS,
    ),
    (
        SURFACE_CACHE_REPAINT_PIXELS,
        TOTAL_SURFACE_CACHE_REPAINT_PIXELS,
    ),
    (SURFACE_CACHE_FULL_PIXELS, TOTAL_SURFACE_CACHE_FULL_PIXELS),
];

/// Words per exported Surface cache record: entity low and high words,
/// presentation code, band, width, height, repaints, reuses, Host time of the
/// last repaint in milliseconds, resident bytes and texture capacity (width and height).
const SURFACE_CACHE_RECORD_WORDS: usize = 12;

/// Totals of the presentation service and the record storage it exports.
pub(crate) struct RenderStatisticsRecord {
    words: [u32; RECORD_WORDS],
    totals: [u32; RECORD_WORDS],
    total_uploaded_bytes: u64,
    /// Whole-Host layout words of the last evaluation boundary.
    layout: Option<[u32; 4]>,
    host_layout: ipp_host_session::statistics::HostGuiLayoutStatistics,
    layout_json: String,
    /// World of the last completed render, whose records a capture reads.
    rendered_world: Option<WorldId>,
    /// Reused scratch for the records export.
    surface_cache_diagnostics: Vec<SurfaceCacheDiagnostic>,
    /// Packed [`SURFACE_CACHE_RECORD_WORDS`]-word records, built when read.
    surface_cache_records: Vec<u32>,
}

impl RenderStatisticsRecord {
    pub(crate) fn new() -> Self {
        Self {
            words: [0; RECORD_WORDS],
            totals: [0; RECORD_WORDS],
            total_uploaded_bytes: 0,
            layout: None,
            host_layout: Default::default(),
            layout_json: String::new(),
            rendered_world: None,
            surface_cache_diagnostics: Vec::new(),
            surface_cache_records: Vec::new(),
        }
    }

    /// Sample every exact World once at the Host evaluation boundary.
    pub(crate) fn record_frame(
        &mut self,
        host: &mut ipp_core::HostRuntime,
        frame: &ipp_core::HostFrameReport,
    ) {
        self.host_layout.record(host, frame);
        self.layout = self.host_layout.words();
    }

    pub(crate) fn layout_json(&mut self) -> &str {
        self.layout_json.clear();
        self.host_layout.write_json(&mut self.layout_json);
        &self.layout_json
    }

    pub(crate) fn layout_json_len(&self) -> usize {
        self.layout_json.len()
    }

    /// Remember the last rendered World and add this frame to the totals.
    pub(crate) fn accumulate(&mut self, world: WorldId, statistics: &RenderStatistics) {
        self.rendered_world = Some(world);
        self.total_uploaded_bytes = (self.total_uploaded_bytes
            + u64::from(statistics.uploaded_bytes))
        .min(MAX_SAFE_INTEGER);

        let frame = per_frame(statistics);

        for (word, total) in ACCUMULATED {
            self.totals[total] = self.totals[total].saturating_add(frame[word]);
        }
    }

    /// Fill the record from the last completed render and return its storage.
    pub(crate) fn fill(&mut self, statistics: &RenderStatistics) -> &[u32; RECORD_WORDS] {
        self.words = per_frame(statistics);
        self.words[TOTAL_UPLOADED_BYTES_LOW] = self.total_uploaded_bytes as u32;
        self.words[TOTAL_UPLOADED_BYTES_HIGH] = (self.total_uploaded_bytes >> 32) as u32;

        for (_, total) in ACCUMULATED {
            self.words[total] = self.totals[total];
        }

        self.with_layout()
    }

    pub(super) fn with_layout(&mut self) -> &[u32; RECORD_WORDS] {
        if let Some(layout) = self.layout {
            self.words[FLAGS] |= FLAG_LAYOUT;
            [
                self.words[GUI_LAYOUT_REFLOWS],
                self.words[GUI_TEXT_MEASUREMENTS],
                self.words[TOTAL_GUI_LAYOUT_REFLOWS],
                self.words[TOTAL_GUI_TEXT_MEASUREMENTS],
            ] = layout;
        }

        &self.words
    }

    pub(super) fn detach(&mut self) {
        self.rendered_world = None;
        self.surface_cache_diagnostics.clear();
        self.surface_cache_records.clear();
    }

    pub(super) fn surface_record_words(&self) -> usize {
        self.surface_cache_records.len()
    }

    /// Fetch diagnostics only on demand for the World of the last completed draw.
    pub(super) fn surface_cache_records(
        &mut self,
        fetch: impl FnOnce(WorldId, &mut Vec<SurfaceCacheDiagnostic>),
    ) -> &[u32] {
        self.surface_cache_records.clear();
        let Some(world) = self.rendered_world else {
            return &self.surface_cache_records;
        };

        self.surface_cache_diagnostics.clear();
        fetch(world, &mut self.surface_cache_diagnostics);

        for diagnostic in &self.surface_cache_diagnostics {
            let entity = diagnostic.entity.to_bits();
            let painted_at_ms = (diagnostic.painted_at * 1_000.0)
                .round()
                .clamp(0.0, f64::from(u32::MAX)) as u32;
            self.surface_cache_records.extend([
                entity as u32,
                (entity >> 32) as u32,
                diagnostic.presentation.code(),
                u32::from(diagnostic.band),
                diagnostic.size[0],
                diagnostic.size[1],
                diagnostic.repaints,
                diagnostic.reuses,
                painted_at_ms,
                diagnostic.resident_bytes,
                diagnostic.capacity[0],
                diagnostic.capacity[1],
            ]);
        }

        debug_assert_eq!(
            self.surface_cache_records.len(),
            self.surface_cache_diagnostics.len() * SURFACE_CACHE_RECORD_WORDS
        );
        &self.surface_cache_records
    }
}

/// Per-frame words of one render's statistics; totals and flags are zero.
fn per_frame(statistics: &RenderStatistics) -> [u32; RECORD_WORDS] {
    let mut words = [0; RECORD_WORDS];
    words[UPLOADED_BYTES] = statistics.uploaded_bytes;
    words[UNSHADOWED_LIGHTS] = statistics.unshadowed_lights;

    words[SHADOW_DRAW_CALLS] = statistics.shadow_draw_calls;
    words[SHADOW_RESIDENT_BYTES] = statistics.shadow_resident_bytes;

    words[GUI_BATCHES] = statistics.gui_batches;
    words[GUI_REBUILDS] = statistics.gui_rebuilds;
    words[GUI_HASHES] = statistics.gui_hashes;
    words[GUI_ALLOCATIONS] = statistics.gui_allocations;
    words[GUI_RESIDENT_BYTES] = statistics.gui_resident_bytes;
    words[GLYPH_MISSES] = statistics.glyph_misses;
    words[GLYPH_POPULATES] = statistics.glyph_populates;
    words[GLYPH_POPULATION_FAILURES] = statistics.glyph_population_failures;
    words[GLYPH_PAGE_RETIREMENTS] = statistics.glyph_page_retirements;
    words[GLYPH_PAGES] = statistics.glyph_pages;
    words[GLYPH_RESIDENT_BYTES] =
        u32::try_from(statistics.glyph_resident_bytes).unwrap_or(u32::MAX);

    words[ANALYTIC_GLYPH_RESIDENT_BYTES] = statistics.analytic_glyph_resident_bytes;
    words[SURFACE_CACHE_REPAINTS] = statistics.surface_cache_repaints;
    words[SURFACE_CACHE_PARTIAL_REPAINTS] = statistics.surface_cache_partial_repaints;
    words[SURFACE_CACHE_REPAINT_PIXELS] = statistics.surface_cache_repaint_pixels;
    words[SURFACE_CACHE_FULL_PIXELS] = statistics.surface_cache_full_pixels;
    words[SURFACE_CACHE_REUSES] = statistics.surface_cache_reuses;
    words[SURFACE_CACHE_DIRECT] = statistics.surface_cache_direct;
    words[SURFACE_CACHE_FALLBACKS] = statistics.surface_cache_fallbacks;
    words[SURFACE_CACHE_ANIMATED] = statistics.surface_cache_animated;
    words[SURFACE_CACHE_ALLOCATIONS] = statistics.surface_cache_allocations;
    words[SURFACE_CACHE_ENTRIES] = statistics.surface_cache_entries;
    words[SURFACE_CACHE_RESIDENT_BYTES] = statistics.surface_cache_resident_bytes;

    words
}

#[cfg(test)]
#[path = "statistics_tests.rs"]
mod tests;
