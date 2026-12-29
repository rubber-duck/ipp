//! CPU storage for Canvas passes. GPU upload history belongs to CanvasBuffers.
use crate::canvas::{Draws, Run};
use ipp_render_scene::canvas::CanvasVertex;

// A busy GUI camera can use several MiB. Keep space for nested image passes
// without multiplying the largest frame by the maximum attachment depth.
const MAX_IDLE_BYTES: usize = 16 * 1024 * 1024;
const MAX_IDLE_PASSES: usize = 4;

#[derive(Default)]
pub(super) struct CanvasScratch {
    idle: Vec<Draws>,
}

impl CanvasScratch {
    // A parent may still be filling its vectors when a child is encoded.
    // Move storage out until the last consumer (including layer ownership)
    // is done. A failed frame simply drops its checked-out vectors.
    pub fn take(&mut self) -> Draws {
        self.idle.pop().unwrap_or_default()
    }

    pub fn recycle(&mut self, mut draws: Draws) {
        draws.reset();
        let bytes = draws.capacity_bytes();
        if bytes == 0 {
            return;
        }

        // Children finish first. Prefer the outer pass on the next draw.
        while self.idle.len() == MAX_IDLE_PASSES
            || bytes + self.idle.iter().map(Draws::capacity_bytes).sum::<usize>() > MAX_IDLE_BYTES
        {
            self.idle.remove(0);
        }

        self.idle.push(draws);
    }
}

impl Draws {
    fn capacity_bytes(&self) -> usize {
        self.vertices.capacity() * size_of::<CanvasVertex>()
            + self.records.capacity() * size_of::<[f32; 4]>()
            + self.runs.capacity() * size_of::<Run>()
    }

    // The retained overlay can also reuse its own storage on invalidation.
    // Do not carry an oversized allocation into a small replacement.
    pub fn reset(&mut self) {
        if self.capacity_bytes() > MAX_IDLE_BYTES {
            *self = Self::default();
            return;
        }

        self.vertices.clear();
        self.records.clear();
        // Release all pipelines and bindings before the storage becomes idle.
        self.runs.clear();
        self.bundle_boundary = 0;
        self.target_size = None;
        self.owner = None;
        self.failed = 0;
        self.mask_pixels = 0;
    }
}

#[cfg(test)]
#[path = "canvas_scratch_tests.rs"]
mod tests;
