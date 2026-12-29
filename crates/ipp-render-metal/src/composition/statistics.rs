//! Measurements of completed Metal submissions. A Surface identity is scoped
//! to its parent World, attachment lifetime and selected child output.

use super::{DrawResources, MetalRenderService};
use crate::device::Target;
use ipp_core::{WorldId, systems::render::plot_presentation::RenderEntity};
use ipp_render_scene::statistics::{
    RenderStatistics, SurfaceCacheDiagnostic, SurfaceCachePresentation,
};

#[derive(Clone, Copy, Default)]
pub(crate) struct ImageHistory {
    repaints: u32,
    reuses: u32,
    painted_at: f64,
}

impl ImageHistory {
    pub(super) fn reused(&mut self, work: &mut RenderStatistics) {
        self.reuses = self.reuses.saturating_add(1);
        work.surface_cache_reuses += 1;
    }

    pub(super) fn repainted(
        &mut self,
        work: &mut RenderStatistics,
        time: f64,
        size: [u32; 2],
        region: Option<[u32; 4]>,
    ) {
        self.repaints = self.repaints.saturating_add(1);
        self.painted_at = time;
        work.surface_cache_repaints += 1;
        work.surface_cache_partial_repaints += u32::from(region.is_some());
        let [w, h] = size;
        let [_, _, rw, rh] = region.unwrap_or([0, 0, w, h]);
        work.surface_cache_full_pixels = work.surface_cache_full_pixels.saturating_add(w * h);
        work.surface_cache_repaint_pixels =
            work.surface_cache_repaint_pixels.saturating_add(rw * rh);
    }
}

fn bytes(target: &Target) -> u32 {
    let [w, h] = target.size();
    w.saturating_mul(h).saturating_mul(if target.layered() {
        8
    } else {
        4
    })
}

impl DrawResources<'_> {
    pub(super) fn observe_surface(
        &mut self,
        entity: RenderEntity,
        presentation: SurfaceCachePresentation,
        band: u8,
        image: Option<&Target>,
        history: ImageHistory,
    ) {
        let (size, resident_bytes) =
            image.map_or(([0, 0], 0), |target| (target.size(), bytes(target)));
        self.surfaces.push((
            entity,
            SurfaceCacheDiagnostic {
                entity: entity.entity,
                presentation,
                band,
                size,
                capacity: size,
                repaints: history.repaints,
                reuses: history.reuses,
                painted_at: history.painted_at,
                resident_bytes,
            },
        ));
    }
}

impl MetalRenderService {
    /// Renderer work in the last successful submission. Uploads include
    /// asset creation, buffer writes and actual inline shader bindings.
    pub fn statistics(&self) -> &RenderStatistics {
        &self.statistics
    }

    /// Time spent waiting for and copying pixels in the latest capture.
    pub fn readback_ms(&self) -> f64 {
        self.readback_ms
    }

    /// Append the requested World's last Surface observations in entity order.
    pub fn surface_cache_diagnostics(&self, world: WorldId, out: &mut Vec<SurfaceCacheDiagnostic>) {
        out.extend(
            self.surfaces
                .iter()
                .filter_map(|(id, diagnostic)| (id.world.id() == world).then_some(*diagnostic)),
        );
    }

    pub(super) fn finish_statistics(
        &mut self,
        mut work: RenderStatistics,
        readback_ms: Option<f64>,
        mut surfaces: Vec<(RenderEntity, SurfaceCacheDiagnostic)>,
    ) {
        // Release detached outputs immediately. An unshown image cannot
        // supply stale content when the attachment next enters the view.
        for state in self.surface_activity.values_mut() {
            if state
                .cached
                .as_ref()
                .is_some_and(|cache| cache.frame != self.frame_number)
            {
                state.cached = None;
            }
        }
        self.projected_paints
            .retain(|_, paint| paint.frame == self.frame_number);
        self.surface_activity
            .retain(|_, state| state.frame == self.frame_number);

        if let Some(duration) = readback_ms {
            self.readback_ms = duration;
        }
        work.shadow_resident_bytes = self.shadows.values().fold(0u32, |bytes, &(size, _, _)| {
            bytes.saturating_add(size.saturating_mul(size).saturating_mul(4))
        });
        work.gui_resident_bytes = self
            .canvas_batches
            .get_mut()
            .gui_bytes()
            .try_into()
            .unwrap_or(u32::MAX);
        let projected = self.projected_paints.values().filter_map(|paint| {
            paint.view.as_ref()?;
            paint.image.as_ref().map(|image| image.target.as_ref())
        });
        for target in self
            .surface_activity
            .values()
            .filter_map(|state| state.cached.as_ref().map(|image| image.target.as_ref()))
            .chain(projected)
        {
            work.surface_cache_entries += 1;
            work.surface_cache_resident_bytes = work
                .surface_cache_resident_bytes
                .saturating_add(bytes(target));
        }
        self.statistics = work;

        // A second view can see an attachment that was culled by the first.
        // Prefer visible evidence, retaining traversal order for equal modes.
        surfaces.sort_by_key(|(id, diagnostic)| {
            (
                *id,
                diagnostic.presentation == SurfaceCachePresentation::Culled,
            )
        });
        surfaces.dedup_by_key(|(id, _)| *id);
        self.surface_scratch = std::mem::replace(&mut self.surfaces, surfaces);
        self.surface_scratch.clear();
    }
}

#[cfg(test)]
#[path = "statistics_tests.rs"]
mod tests;
