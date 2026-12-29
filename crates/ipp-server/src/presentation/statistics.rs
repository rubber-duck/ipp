//! JSON renderer observations for `RenderStatisticsSnapshot`, separate from capture stamps.
//!
//! The groups and names follow `packages/ipp-client/src/presentation.ts`, which
//! the worker fills from the packed WASM record: per-frame counters describe the latest completed draw
//! and `total*` counters accumulate over every render of this presentation.
//! Identities that JavaScript reads as `bigint` are decimal strings.

use std::fmt::Write;

use ipp_core::systems::render::statistics::{RenderStatistics, SurfaceCacheDiagnostic};

/// Hardware identity of the attached device.
pub struct DeviceInfo<'a> {
    /// Native graphics API.
    pub api: &'a str,
    /// Driver version where reported.
    pub version: &'a str,
    /// Hardware identity from the renderer.
    pub renderer: &'a str,
}

/// Running totals of the per-frame counters, saturating like the WASM record.
#[derive(Default)]
pub struct StatisticsTotals {
    uploaded_bytes: u64,
    gui: [u32; 7],
    layout: ipp_host_session::statistics::HostGuiLayoutStatistics,
    surface_cache: [u32; 8],
}

impl StatisticsTotals {
    /// Add one completed render: a few additions per frame in this Host.
    pub fn accumulate(&mut self, statistics: &RenderStatistics) {
        self.uploaded_bytes = self
            .uploaded_bytes
            .saturating_add(u64::from(statistics.uploaded_bytes))
            .min((1 << 53) - 1);

        for (total, frame) in self.gui.iter_mut().zip(gui_accumulated(statistics)) {
            *total = total.saturating_add(frame);
        }

        for (total, frame) in self
            .surface_cache
            .iter_mut()
            .zip(surface_cache_accumulated(statistics))
        {
            *total = total.saturating_add(frame);
        }
    }

    /// Include ordinary layout work across all Worlds.
    pub fn record_frame(
        &mut self,
        host: &mut ipp_core::HostRuntime,
        frame: &ipp_core::HostFrameReport,
    ) {
        self.layout.record(host, frame);
    }
}

fn gui_accumulated(statistics: &RenderStatistics) -> [u32; 7] {
    [
        statistics.gui_rebuilds,
        statistics.gui_hashes,
        statistics.gui_allocations,
        statistics.glyph_misses,
        statistics.glyph_populates,
        statistics.glyph_population_failures,
        statistics.glyph_page_retirements,
    ]
}

fn surface_cache_accumulated(statistics: &RenderStatistics) -> [u32; 8] {
    [
        statistics.surface_cache_repaints,
        statistics.surface_cache_reuses,
        statistics.surface_cache_direct,
        statistics.surface_cache_fallbacks,
        statistics.surface_cache_allocations,
        statistics.surface_cache_partial_repaints,
        statistics.surface_cache_repaint_pixels,
        statistics.surface_cache_full_pixels,
    ]
}

/// Encode the last completed render and cumulative work for a native presentation.
pub fn snapshot(
    statistics: &RenderStatistics,
    records: &[SurfaceCacheDiagnostic],
    totals: &StatisticsTotals,
    readback_ms: f64,
    device: DeviceInfo<'_>,
) -> String {
    let mut json = format!(
        "{{\"readbackMs\":{readback_ms},\"frame\":{{\"uploadedBytes\":{},\"totalUploadedBytes\":{},\"unshadowedLights\":{}}}",
        statistics.uploaded_bytes, totals.uploaded_bytes, statistics.unshadowed_lights
    );

    write!(
        json,
        ",\"shadows\":{{\"shadowDrawCalls\":{},\"shadowResidentBytes\":{}}}",
        statistics.shadow_draw_calls, statistics.shadow_resident_bytes
    )
    .expect("string write");

    let [
        total_rebuilds,
        total_hashes,
        total_allocations,
        total_misses,
        total_populates,
        total_failures,
        total_retirements,
    ] = totals.gui;
    write!(
        json,
        ",\"gui\":{{\"guiBatches\":{},\"guiRebuilds\":{},\"guiHashes\":{},\"guiAllocations\":{},\"guiResidentBytes\":{},\"glyphMisses\":{},\"glyphPopulates\":{},\"glyphPopulationFailures\":{},\"glyphPageRetirements\":{},\"glyphPages\":{},\"glyphResidentBytes\":{},\"totalGuiRebuilds\":{total_rebuilds},\"totalGuiHashes\":{total_hashes},\"totalGuiAllocations\":{total_allocations},\"totalGlyphMisses\":{total_misses},\"totalGlyphPopulates\":{total_populates},\"totalGlyphPopulationFailures\":{total_failures},\"totalGlyphPageRetirements\":{total_retirements}",
        statistics.gui_batches,
        statistics.gui_rebuilds,
        statistics.gui_hashes,
        statistics.gui_allocations,
        statistics.gui_resident_bytes,
        statistics.glyph_misses,
        statistics.glyph_populates,
        statistics.glyph_population_failures,
        statistics.glyph_page_retirements,
        statistics.glyph_pages,
        u32::try_from(statistics.glyph_resident_bytes).unwrap_or(u32::MAX),
    )
    .expect("string write");

    if let Some([reflows, measurements, total_reflows, total_measurements]) = totals.layout.words()
    {
        write!(json, ",\"guiLayoutReflows\":{reflows},\"guiTextMeasurements\":{measurements},\"totalGuiLayoutReflows\":{total_reflows},\"totalGuiTextMeasurements\":{total_measurements}").expect("string write");
    }
    json.push('}');

    json.push_str(",\"guiLayout\":");
    totals.layout.write_json(&mut json);

    let [
        total_repaints,
        total_reuses,
        total_direct,
        total_fallbacks,
        total_allocations,
        total_partial_repaints,
        total_repaint_pixels,
        total_full_pixels,
    ] = totals.surface_cache;
    write!(json, ",\"surfaces\":{{\"totalSurfaceCachePartialRepaints\":{total_partial_repaints},\"totalSurfaceCacheRepaintPixels\":{total_repaint_pixels},\"totalSurfaceCacheFullPixels\":{total_full_pixels}").expect("string write");
    write!(
        json,
        ",\"analyticGlyphResidentBytes\":{},\"surfaceCacheRepaints\":{},\"surfaceCachePartialRepaints\":{},\"surfaceCacheRepaintPixels\":{},\"surfaceCacheFullPixels\":{},\"surfaceCacheReuses\":{},\"surfaceCacheDirect\":{},\"surfaceCacheFallbacks\":{},\"surfaceCacheAnimated\":{},\"surfaceCacheAllocations\":{},\"surfaceCacheEntries\":{},\"surfaceCacheResidentBytes\":{},\"totalSurfaceCacheRepaints\":{total_repaints},\"totalSurfaceCacheReuses\":{total_reuses},\"totalSurfaceCacheDirect\":{total_direct},\"totalSurfaceCacheFallbacks\":{total_fallbacks},\"totalSurfaceCacheAllocations\":{total_allocations},\"surfaceCaches\":[",
        statistics.analytic_glyph_resident_bytes,
        statistics.surface_cache_repaints,
        statistics.surface_cache_partial_repaints,
        statistics.surface_cache_repaint_pixels,
        statistics.surface_cache_full_pixels,
        statistics.surface_cache_reuses,
        statistics.surface_cache_direct,
        statistics.surface_cache_fallbacks,
        statistics.surface_cache_animated,
        statistics.surface_cache_allocations,
        statistics.surface_cache_entries,
        statistics.surface_cache_resident_bytes,
    )
    .expect("string write");

    for (index, record) in records.iter().enumerate() {
        let painted_at_ms = (record.painted_at * 1_000.0)
            .round()
            .clamp(0.0, f64::from(u32::MAX)) as u32;
        write!(
            json,
            "{}{{\"entity\":\"{}\",\"mode\":{},\"band\":{},\"width\":{},\"height\":{},\"capacityWidth\":{},\"capacityHeight\":{},\"repaints\":{},\"reuses\":{},\"paintedAtMs\":{painted_at_ms},\"residentBytes\":{}}}",
            if index == 0 { "" } else { "," },
            record.entity.to_bits(),
            record.presentation.code(),
            record.band,
            record.size[0],
            record.size[1],
            record.capacity[0],
            record.capacity[1],
            record.repaints,
            record.reuses,
            record.resident_bytes,
        )
        .expect("string write");
    }

    write!(
        json,
        "]}},\"device\":{{\"api\":{},\"version\":{},\"renderer\":{}}}}}",
        quoted(device.api),
        quoted(device.version),
        quoted(device.renderer)
    )
    .expect("string write");
    json
}

/// A JSON string literal, escaping quotes, backslashes and control characters.
fn quoted(value: &str) -> String {
    let mut json = String::with_capacity(value.len() + 2);
    json.push('"');
    for character in value.chars() {
        match character {
            '"' => json.push_str("\\\""),
            '\\' => json.push_str("\\\\"),
            character if character.is_control() => {
                write!(json, "\\u{:04x}", u32::from(character)).expect("string write")
            }
            character => json.push(character),
        }
    }

    json.push('"');
    json
}

#[cfg(test)]
mod tests {
    use super::*;
    use ipp_core::{EntityId, systems::render::statistics::SurfaceCachePresentation};

    #[test]
    fn native_upload_totals_cross_four_gib_and_stop_at_exact_js_integers() {
        let statistics = RenderStatistics {
            uploaded_bytes: 1 << 30,
            ..Default::default()
        };
        let mut totals = StatisticsTotals::default();
        for _ in 0..5 {
            totals.accumulate(&statistics);
        }

        let record = SurfaceCacheDiagnostic {
            entity: EntityId::from_bits(12),
            presentation: SurfaceCachePresentation::Culled,
            band: 0,
            size: [30, 20],
            capacity: [32, 24],
            repaints: 2,
            reuses: 3,
            painted_at: 0.,
            resident_bytes: 3072,
        };
        let json = snapshot(
            &statistics,
            &[record],
            &totals,
            0.,
            DeviceInfo {
                api: "WebGPU",
                version: "",
                renderer: "a\"b\nc",
            },
        );
        assert!(json.contains(r#""totalUploadedBytes":5368709120"#));
        assert!(json.contains(r#""capacityWidth":32,"capacityHeight":24"#));
        assert!(json.contains(r#""renderer":"a\"b\u000ac""#));

        totals.uploaded_bytes = (1 << 53) - 2;
        totals.accumulate(&statistics);
        assert_eq!(totals.uploaded_bytes, (1 << 53) - 1);
    }
}
