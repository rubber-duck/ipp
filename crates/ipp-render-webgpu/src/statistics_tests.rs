use super::*;
use crate::canvas_images::CacheEntry;
use ipp_core::EntityId;
use ipp_render_scene::statistics::SurfaceCachePresentation as Mode;

#[test]
fn culled_and_direct_modes_are_reported_per_world_without_cache_work() {
    let a = EntityId::from_bits(5);
    let b = EntityId::from_bits(2);
    let mut entry = CacheEntry::default();
    let mut work = RenderWork::default();
    work.observe(WorldId(4), entry.record(a, Mode::Culled, 1.0));
    assert_eq!(work.statistics, RenderStatistics::default());
    work.observe(WorldId(7), entry.record(a, Mode::Interaction, 1.0));
    work.observe(WorldId(4), entry.record(b, Mode::Near, 1.0));
    work.observe(WorldId(4), entry.record(b, Mode::Fallback, 2.0));
    let mut out = Vec::new();
    work.surface_cache_diagnostics(WorldId(4), &mut out);
    assert_eq!(out.len(), 2);
    assert_eq!((out[0].entity, out[0].presentation), (b, Mode::Fallback));
    assert_eq!((out[1].entity, out[1].presentation), (a, Mode::Culled));
    assert_eq!(out[1].resident_bytes, 0);
    assert_eq!(work.statistics.surface_cache_fallbacks, 1);
    assert_eq!(work.statistics.surface_cache_direct, 3);
    assert_eq!(work.statistics.surface_cache_entries, 0);
}

#[test]
fn cache_history_distinguishes_repaint_reuse_and_retirement() {
    let entity = EntityId::from_bits(7);
    let mut entry = CacheEntry::default();
    let mut work = RenderWork::default();
    let mut image = entry.record(entity, Mode::Repainted, 0.75);
    image.size = [7, 5];
    work.repaint(image.size, None);
    work.observe(WorldId(1), image);
    work.observe(WorldId(1), entry.record(entity, Mode::Reused, 1.25));
    let hidden = entry.record(entity, Mode::Culled, 2.0);
    assert_eq!(
        (hidden.repaints, hidden.reuses, hidden.painted_at),
        (1, 1, 0.75)
    );
    assert_eq!(hidden.capacity, [0; 2]);
    assert_eq!(work.statistics.surface_cache_repaint_pixels, 35);
    assert_eq!(work.statistics.surface_cache_full_pixels, 35);
    assert_eq!(work.statistics.surface_cache_reuses, 1);
    assert_eq!(work.statistics.surface_cache_repaints, 1);
}

#[test]
fn automatic_surface_paint_counts_pixels_without_an_authored_policy_record() {
    let mut work = RenderWork::default();
    work.repaint([24, 16], None);
    assert_eq!(work.statistics.surface_cache_repaints, 1);
    assert_eq!(work.statistics.surface_cache_full_pixels, 384);
    assert_eq!(work.statistics.surface_cache_repaint_pixels, 384);
    assert!(work.surfaces.is_empty());
}

#[test]
fn culled_secondary_view_does_not_hide_visible_attachment() {
    let mut work = RenderWork::default();
    let mut entry = CacheEntry::default();
    let anchor = EntityId::from_bits(3);
    work.observe(WorldId(1), entry.record(anchor, Mode::Near, 1.));
    work.observe(WorldId(1), entry.record(anchor, Mode::Culled, 1.));
    assert_eq!(work.surfaces[0].1.presentation, Mode::Near);
}

#[test]
fn unavailable_cutout_does_not_count_as_direct_presentation() {
    let mut work = RenderWork::default();
    let mut entry = CacheEntry::default();
    work.observe_presentation(
        WorldId(3),
        entry.record(EntityId::from_bits(5), Mode::Unavailable, 0.),
    );
    assert_eq!(work.surfaces[0].1.presentation, Mode::Unavailable);
    assert_eq!(work.statistics, RenderStatistics::default());
}

#[test]
fn damaged_image_reports_only_scissored_texels_as_replayed() {
    let mut work = RenderWork::default();
    work.repaint([100, 50], Some([4, 8, 7, 9]));
    assert_eq!(work.statistics.surface_cache_repaints, 1);
    assert_eq!(work.statistics.surface_cache_partial_repaints, 1);
    assert_eq!(work.statistics.surface_cache_repaint_pixels, 63);
    assert_eq!(work.statistics.surface_cache_full_pixels, 5000);
}
