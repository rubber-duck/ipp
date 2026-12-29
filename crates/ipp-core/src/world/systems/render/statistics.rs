//! Data reported by presentation adapters. The World does not store or evaluate these observations.

use crate::EntityId;

/// Diagnostic statistics of the last completed render.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderStatistics {
    /// Vertex/index/pixel uploads accounted by this submission, including resource
    /// uploads completed since the previous completed render and pending shared
    /// service work once. Later worlds do not recount the same allocation.
    /// Analytic Surface glyph runs count when their retained instance stream is
    /// created or replaced; unchanged runs upload nothing.
    pub uploaded_bytes: u32,
    /// Selected shadow-requesting lights left unshadowed by capacity/allocation fallback.
    pub unshadowed_lights: u32,
    /// Depth-only mesh submissions, separate from visible forward draws.
    pub shadow_draw_calls: u32,
    /// Private depth allocation estimate (four bytes per texel).
    pub shadow_resident_bytes: u32,
    /// Retained GUI box and glyph batches drawn. Consecutive batches of a Surface
    /// share draws, which `RenderFrameSummary::draw_calls` counts.
    pub gui_batches: u32,
    /// GUI box primitives whose CPU geometry was regenerated, plus glyph batches
    /// rebuilt after a text edit or the retirement of an atlas page they sampled.
    pub gui_rebuilds: u32,
    /// Retained GUI boxes and text runs whose inputs were hashed to find whether
    /// they changed: those their Canvas's paint revision may have changed. Boxes and
    /// runs a revision kept from the one last drawn are not hashed.
    pub gui_hashes: u32,
    /// Retained GUI batches written to GPU storage during this frame.
    pub gui_allocations: u32,
    /// Resident bytes of retained per-Surface GUI GPU storage across every World
    /// presented through this context.
    pub gui_resident_bytes: u32,
    /// Distinct glyph atlas entries that visible text demanded but did not find
    /// during this submission, including entries the population budget or a failure
    /// back-off defers to a later frame.
    pub glyph_misses: u32,
    /// Glyph atlas entries rasterized during this submission, before the main pass.
    /// Entries deferred by the shared time budget count as misses. Their runs
    /// draw analytically until coverage is ready.
    pub glyph_populates: u32,
    /// Recoverable glyph atlas allocation or rasterization failures during this
    /// submission. Each glyph backs off and its text uses analytic glyphs meanwhile.
    pub glyph_population_failures: u32,
    /// Glyph atlas pages retired since the previous completed submission: idle past
    /// the renderer's limit, reclaimed under allocation pressure or released when no
    /// World demands any glyph. Context loss is not counted.
    pub glyph_page_retirements: u32,
    /// Number of resident glyph atlas pages shared by every World on this context.
    pub glyph_pages: u32,
    /// Total resident bytes occupied by the shared glyph atlas page textures: one
    /// byte per texel of single-channel coverage.
    pub glyph_resident_bytes: usize,
    /// Resident bytes of retained analytic Surface glyph instance streams across every
    /// World presented through this context, sixteen `f32` lanes per instance.
    pub analytic_glyph_resident_bytes: u32,
    /// Surface images repainted during this submission, including required projected
    /// Canvas images shared across their separated layers,
    /// before the main pass. Each repaint also counts its primitive draws.
    pub surface_cache_repaints: u32,
    /// Repaints preserving pixels outside a bounded damaged rectangle.
    pub surface_cache_partial_repaints: u32,
    /// Texels cleared/replayed in successful image repaints this frame.
    pub surface_cache_repaint_pixels: u32,
    /// Active texels those images would have repainted without damage tracking.
    pub surface_cache_full_pixels: u32,
    /// Surface images presented without repainting, including each shared
    /// projected Canvas image. Projected images may submit several mesh patches.
    pub surface_cache_reuses: u32,
    /// Opted-in visible Surfaces presented directly: inside their direct distance,
    /// under GUI interaction, after a fallback, while animated or without cache
    /// support. Culled Surfaces count in none of the cache counters.
    pub surface_cache_direct: u32,
    /// Opted-in Surfaces presented directly because the byte budget, a zero budget,
    /// or a recoverable allocation, repaint or composite failure and its retry
    /// interval left no usable image. Also counted in `surface_cache_direct`.
    pub surface_cache_fallbacks: u32,
    /// Opted-in visible Surfaces presented directly because their paint changed and
    /// was repainted at the refresh cap on every recent frame, where repainting costs
    /// more than drawing directly. Also counted in `surface_cache_direct`.
    pub surface_cache_animated: u32,
    /// Cache images created or resized during this submission; each is repainted
    /// before it is shown.
    pub surface_cache_allocations: u32,
    /// Resident optional cache and required projected Canvas images across every
    /// World presented through this context,
    /// after this submission's releases.
    pub surface_cache_entries: u32,
    /// Resident bytes of optional cache and required projected Canvas images across this
    /// context, including four ownership bytes per texel for separated images.
    pub surface_cache_resident_bytes: u32,
}

/// How an opted-in Surface was presented by the last completed frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SurfaceCachePresentation {
    /// Direct presentation because the Surface is inside its direct distance.
    Near,
    /// Direct presentation because its GUI content has live focus, hover, press or capture.
    Interaction,
    /// Direct presentation after budget pressure or a recoverable allocation or
    /// repaint failure.
    Fallback,
    /// No usable image. Affine geometry presents directly; required projected
    /// presentation remains unavailable without substituting affine geometry.
    Unavailable,
    /// Direct presentation because the Surface's paint changed and was repainted at
    /// its refresh cap on `SURFACE_CACHE_ANIMATED_FRAMES` consecutive frames; it
    /// returns to its image once the paint holds for `SURFACE_CACHE_SETTLE_FRAMES`.
    Animated,
    /// Outside the view; neither drawn nor repainted.
    Culled,
    /// Composited from the existing image without repainting.
    Reused,
    /// Repainted into its image, then composited.
    Repainted,
    /// Direct presentation because the Surface separates its canvas's layers
    /// along its normal, which one flat image cannot show.
    Layered,
}

impl SurfaceCachePresentation {
    /// Stable numeric code used by diagnostic exports, in declaration order.
    pub const fn code(self) -> u32 {
        match self {
            Self::Near => 0,
            Self::Interaction => 1,
            Self::Fallback => 2,
            Self::Unavailable => 3,
            Self::Culled => 4,
            Self::Reused => 5,
            Self::Repainted => 6,
            Self::Animated => 7,
            Self::Layered => 8,
        }
    }

    /// Whether the Surface was drawn directly rather than from its image.
    pub const fn is_direct(self) -> bool {
        matches!(
            self,
            Self::Near
                | Self::Interaction
                | Self::Fallback
                | Self::Unavailable
                | Self::Animated
                | Self::Layered
        )
    }
}

/// Read-only state of one Surface's optional or required presentation images.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceCacheDiagnostic {
    /// Live generational entity identity within its World.
    pub entity: EntityId,
    /// Presentation selected by the last completed frame.
    pub presentation: SurfaceCachePresentation,
    /// Selected distance/quality band; 0 selects near quality. Affine optional
    /// caching presents directly in band 0; projected geometry still uses images.
    pub band: u8,
    /// Common resident image dimensions in texels; zero without an image.
    pub size: [u32; 2],
    /// Allocated texture capacity, including growth headroom; zero without an image.
    pub capacity: [u32; 2],
    /// Image repaints since the entry was created, summed over separated layers.
    pub repaints: u32,
    /// Image reuses since the entry was created, summed over separated layers.
    pub reuses: u32,
    /// Host presentation time in seconds of the last repaint.
    pub painted_at: f64,
    /// Aggregate resident image bytes, four per texel across separated layers.
    pub resident_bytes: u32,
}
