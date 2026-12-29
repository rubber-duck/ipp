//! Statistics are collected during encoding and published only after submission succeeds.

use ipp_core::WorldId;
use ipp_render_scene::statistics::{
    RenderStatistics, SurfaceCacheDiagnostic, SurfaceCachePresentation,
};

#[derive(Default)]
pub(super) struct RenderWork {
    pub statistics: RenderStatistics,
    surfaces: Vec<(WorldId, SurfaceCacheDiagnostic)>,
}

impl RenderWork {
    /// One physical repaint, including automatic analytic images
    /// that have no authored SurfaceCache record.
    pub fn repaint(&mut self, size: [u32; 2], region: Option<[u32; 4]>) {
        let pixels = size[0].saturating_mul(size[1]);
        let stats = &mut self.statistics;
        stats.surface_cache_repaints += 1;
        stats.surface_cache_partial_repaints += u32::from(region.is_some());
        let dirty = region.map_or(pixels, |[_, _, w, h]| w.saturating_mul(h));
        stats.surface_cache_repaint_pixels =
            stats.surface_cache_repaint_pixels.saturating_add(dirty);
        stats.surface_cache_full_pixels = stats.surface_cache_full_pixels.saturating_add(pixels);
    }

    pub fn observe(&mut self, world: WorldId, surface: SurfaceCacheDiagnostic) {
        use SurfaceCachePresentation as Mode;
        let stats = &mut self.statistics;
        match surface.presentation {
            Mode::Culled | Mode::Repainted => {}
            Mode::Reused => stats.surface_cache_reuses += 1,
            mode => {
                stats.surface_cache_direct += 1;
                stats.surface_cache_fallbacks += u32::from(mode == Mode::Fallback);
                stats.surface_cache_animated += u32::from(mode == Mode::Animated);
            }
        }

        self.observe_presentation(world, surface);
    }

    /// Retain the selected mode even when required geometry is unavailable
    /// and no direct presentation was possible.
    pub fn observe_presentation(&mut self, world: WorldId, surface: SurfaceCacheDiagnostic) {
        use SurfaceCachePresentation as Mode;
        // A shared output can appear in more than one presenting Camera.
        // Count each pass, but report a single final decision per entity.
        let key = (world, surface.entity);
        match self
            .surfaces
            .binary_search_by_key(&key, |(owner, record)| (*owner, record.entity))
        {
            Ok(index)
                if surface.presentation == Mode::Culled
                    && self.surfaces[index].1.presentation != Mode::Culled => {}
            Ok(index) => self.surfaces[index] = (world, surface),
            Err(index) => self.surfaces.insert(index, (world, surface)),
        }
    }

    pub fn surface_cache_diagnostics(&self, world: WorldId, out: &mut Vec<SurfaceCacheDiagnostic>) {
        out.extend(
            self.surfaces
                .iter()
                .filter(|(owner, _)| *owner == world)
                .map(|(_, record)| *record),
        );
    }
}

#[cfg(test)]
#[path = "statistics_tests.rs"]
mod tests;
