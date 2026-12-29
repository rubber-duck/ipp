//! Frame summaries returned by every render and the statistics kept beside them.
//!
//! The summary is the host's observation of a completed render. Statistics are
//! diagnostics: they are read on demand and never drive eviction, release or
//! readiness.

/// Work of one completed render call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderFrameSummary {
    /// GPU draw submissions, in stable prepared order.
    pub draw_calls: u32,
    /// Submitted triangles, including repeated instances of shared geometry.
    pub triangles: u32,
    /// Instances skipped because their mesh could not acquire GPU residency.
    /// CPU geometry remains usable; resource reload permits another upload.
    /// Also counts Surface primitives skipped for a missing resource, including
    /// those still omitted from a reused partial image, and each
    /// Surface submission, direct or into a cache image, whose retained GUI
    /// storage could not be allocated or written or is waiting to retry after
    /// such a failure: its boxes are skipped and its text draws analytically.
    pub failed_draw_calls: u32,
    /// The selected camera cannot represent this viewport; the frame is clear.
    /// Selection and session state remain available for repair or resize.
    pub invalid_camera: bool,
}

pub use ipp_render_scene::statistics::{RenderStatistics, RenderUploadCounter};

/// Work accumulated while one render submits: its summary and statistics.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RenderFrameWork {
    pub(crate) summary: RenderFrameSummary,
    pub(crate) statistics: RenderStatistics,
}

impl RenderFrameWork {
    pub fn image_repaint(&mut self, size: [u32; 2], region: Option<[u32; 4]>) {
        let full = size[0].saturating_mul(size[1]);
        let pixels = region.map_or(full, |rect| rect[2].saturating_mul(rect[3]));
        self.statistics.surface_cache_partial_repaints += u32::from(region.is_some());
        self.statistics.surface_cache_repaint_pixels = self
            .statistics
            .surface_cache_repaint_pixels
            .saturating_add(pixels);
        self.statistics.surface_cache_full_pixels = self
            .statistics
            .surface_cache_full_pixels
            .saturating_add(full);
    }

    /// Count one draw submission of `triangles` triangles.
    pub(crate) fn draw(&mut self, triangles: u32) {
        self.summary.draw_calls += 1;
        self.summary.triangles += triangles;
    }

    /// Count one draw skipped for missing GPU residency.
    pub(crate) fn failed_draw(&mut self) {
        self.summary.failed_draw_calls += 1;
    }

    /// Count bytes this submission wrote to GPU storage.
    pub(crate) fn uploaded(&mut self, bytes: usize) {
        self.statistics.uploaded_bytes = self
            .statistics
            .uploaded_bytes
            .saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX));
    }
}
