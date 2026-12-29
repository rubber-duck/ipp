//! Presentation policy for optional Surface images. State is local to one
//! attachment lifetime and is unchanged for culled frames.

/// Consecutive planned frames whose paint changed and were each repainted at the
/// refresh cap, after which a cached Surface presents directly as
/// `Animated`. A repaint then costs more than drawing the
/// Surface directly, since every such frame also composites the new image.
pub const SURFACE_CACHE_ANIMATED_FRAMES: u32 = 4;

/// Consecutive planned frames without a paint change after which an animated
/// Surface returns to cached presentation, repainting its stale image first.
pub const SURFACE_CACHE_SETTLE_FRAMES: u32 = 8;

/// Tracks when a Surface repaints so often that direct drawing saves work.
#[derive(Clone, Copy, Debug, Default)]
pub struct SurfaceRefresh {
    repaint_streak: u32,
    animated: bool,
    settled: u32,
}

impl SurfaceRefresh {
    /// Check before selecting an image. While animated, wait until the paint
    /// stays unchanged before attempting to reuse or refresh its image.
    pub fn direct_while_animated(&mut self, force_cache: bool, paint_changed: bool) -> bool {
        if force_cache {
            *self = Self::default();
        }
        if !self.animated {
            return false;
        }

        self.settled = if paint_changed {
            0
        } else {
            self.settled + 1
        };
        if self.settled < SURFACE_CACHE_SETTLE_FRAMES {
            return true;
        }

        *self = Self::default();
        false
    }

    /// Check a planned frame before submitting it. Count only consecutive
    /// changes due at the refresh cap, excluding initial and forced repaints.
    pub fn capped_repaint(&mut self, force_cache: bool, changed_and_due: bool) -> bool {
        if force_cache || !changed_and_due {
            self.repaint_streak = 0;
            return false;
        }

        if self.repaint_streak < SURFACE_CACHE_ANIMATED_FRAMES {
            self.repaint_streak += 1;
            return false;
        }

        self.animated = true;
        self.settled = 0;
        true
    }
}
