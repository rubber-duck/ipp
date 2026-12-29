use super::*;

#[test]
fn distinguishes_full_and_partial_image_work_from_reuse() {
    let mut image = ImageHistory::default();
    let mut work = RenderStatistics::default();
    image.repainted(&mut work, 1.0, [100, 50], None);
    image.repainted(&mut work, 2.0, [100, 50], Some([10, 5, 15, 11]));
    image.reused(&mut work);

    assert_eq!(image.repaints, 2);
    assert_eq!(image.reuses, 1);
    assert_eq!(image.painted_at, 2.0);
    assert_eq!(work.surface_cache_repaints, 2);
    assert_eq!(work.surface_cache_partial_repaints, 1);
    assert_eq!(work.surface_cache_reuses, 1);
    assert_eq!(work.surface_cache_full_pixels, 10_000);
    assert_eq!(work.surface_cache_repaint_pixels, 5_165);
}
