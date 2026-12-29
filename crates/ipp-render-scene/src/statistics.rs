//! Shared accounting of renderer work between submissions.

pub use ipp_core::systems::render::statistics::{
    RenderStatistics, SurfaceCacheDiagnostic, SurfaceCachePresentation,
};

/// Bytes resource loaders upload between completed renders.
///
/// Loaders run in the Host's asset lifecycle, outside `render`, and the device has
/// no accounting of its own, so the Service shares this counter with them.
#[derive(Clone, Debug, Default)]
pub struct RenderUploadCounter {
    bytes: std::rc::Rc<std::cell::Cell<u32>>,
}

impl RenderUploadCounter {
    /// Record a completed upload of `bytes`.
    pub fn add(&self, bytes: usize) {
        self.bytes.set(
            self.bytes
                .get()
                .saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX)),
        );
    }

    /// Take the uploads recorded since the last completed render.
    pub fn take(&self) -> u32 {
        self.bytes.replace(0)
    }
}
