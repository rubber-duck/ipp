//! GPU coverage passes for Canvas devices that store analytic paths in buffers.

use std::{collections::HashMap, ops::Range};

use ipp_core::services::asset_management::formats::font::FontGlyph;

use crate::{
    glyph_atlas::{
        GlyphAtlas, GlyphAtlasEntry, GlyphDraw, GlyphKey, GlyphRaster, MAX_POPULATES_PER_FRAME,
    },
    path_cache::PathPages,
};

/// One triangle strip instance. Both devices read two float4s and one packed uint.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GlyphInstance {
    /// Left, top, right and bottom in clip space.
    pub clip: [f32; 4],
    /// Local coordinates in increasing font Y order.
    pub bounds: [f32; 4],
    /// First record of the original nonzero winding path.
    pub start: u32,
}

/// A single atlas render pass with contiguous instances per path buffer.
pub struct GlyphPass<'a, P: PathPages> {
    /// Target page binding.
    pub page: &'a <P::GlyphPages as crate::glyph_atlas::GlyphDevice>::GlyphAtlasPage,
    /// Clear fresh pages, load existing images on all subsequent passes.
    pub clear: bool,
    /// GPU data indexed by the draw ranges.
    pub instances: Vec<GlyphInstance>,
    /// Path storage and the corresponding instance range.
    pub draws: Vec<(&'a P::Buffer, Range<u32>)>,
}

/// Work on glyph coverage in a submitted frame.
#[derive(Clone, Copy, Default)]
pub struct GlyphStatistics {
    /// Distinct nonresident keys requested.
    pub misses: u32,
    /// Images rendered into the atlas.
    pub populates: u32,
    /// Failed allocations.
    pub failures: u32,
    /// Live pages.
    pub pages: u32,
    /// Live R8 storage.
    pub bytes: usize,
    /// Pages released since the last frame.
    pub retired: u32,
}

// A demanded slot cannot be evicted until the next publication. Resolve it
// once per frame even if the same letter occurs in hundreds of text runs.
#[derive(Default)]
struct Request {
    frame: u64,
    image: Option<GlyphAtlasEntry>,
    first: bool,
}

pub(crate) struct GlyphImages<P: PathPages> {
    atlas: GlyphAtlas<P::GlyphPages>,
    demand: HashMap<GlyphKey, Request>,
    stats: GlyphStatistics,
    pending: Vec<GlyphDraw<(P::Buffer, u32)>>,
    pixels_left: usize,
    pub(crate) first_draws: usize,
}

impl<P: PathPages> Default for GlyphImages<P> {
    fn default() -> Self {
        Self {
            atlas: GlyphAtlas::new(P::GlyphPages::default()),
            demand: HashMap::new(),
            stats: GlyphStatistics::default(),
            pending: Vec::new(),
            pixels_left: 0,
            first_draws: 0,
        }
    }
}

impl<P: PathPages> GlyphImages<P> {
    pub fn next_frame(&mut self) {
        // An early return during composition must not publish unwritten texels.
        for draw in self.pending.drain(..) {
            self.atlas.discard_population(draw.key);
        }
        self.atlas.begin_frame();
        let now = self.atlas.frame();
        // Keep last frame's leases until we know which keys survived the edit.
        self.demand.retain(|key, seen| {
            if now - seen.frame <= 1 {
                true
            } else {
                self.atlas.release(std::slice::from_ref(key));
                false
            }
        });
        self.atlas.release_if_unused();
        self.atlas.begin_publication();
        self.stats = GlyphStatistics::default();
        self.first_draws = 0;
        // Bound both the number of draws and the rasterized area.
        self.pixels_left = 64 * 1024;
    }

    pub fn replay(&mut self) {
        // next_frame retained only the preceding frame's leases.
        for request in self.demand.values_mut() {
            request.frame = self.atlas.frame();
        }
    }

    pub fn statistics(&mut self) -> GlyphStatistics {
        GlyphStatistics {
            pages: self.atlas.page_count(),
            bytes: self.atlas.resident_bytes(),
            retired: self.atlas.take_retired_pages(),
            ..self.stats
        }
    }

    pub fn resolve(
        &mut self,
        device: &P::Device,
        key: GlyphKey,
        glyph: &FontGlyph,
        units: u32,
        outline: impl FnOnce() -> Option<(P::Buffer, u32)>,
    ) -> Option<(GlyphAtlasEntry, &P::Buffer)> {
        if glyph.contours.is_empty() {
            return None;
        }

        let frame = self.atlas.frame();
        let request = self.demand.entry(key).or_insert_with(|| {
            self.atlas.acquire(&[key]);
            Request::default()
        });
        if request.frame == frame {
            self.first_draws += usize::from(request.first);
            let entry = request.image?;
            return Some((entry, self.atlas.page_texture(entry.page_index)?));
        }

        request.frame = frame;
        request.first = false;
        request.image = self.atlas.get(&key).copied();
        let entry = if let Some(entry) = request.image {
            entry
        } else {
            self.stats.misses += 1;
            if !self.atlas.reused(key) {
                request.first = true;
                self.first_draws += 1;
                return None;
            }
            if self.atlas.population_deferred(&key)
                || self.stats.populates + self.stats.failures >= MAX_POPULATES_PER_FRAME as u32
            {
                return None;
            }

            // The analytic first draw uploaded the exact path we need. If it aged
            // out, let the fallback draw restore it before trying the atlas again.
            let Some(path) = outline() else {
                request.first = true;
                self.first_draws += 1;
                return None;
            };
            let raster = GlyphRaster::new(key, glyph.bounds, units);
            self.pixels_left = self.pixels_left.checked_sub(raster.pixels()?)?;
            let Ok(draw) = raster.plan(&mut self.atlas, device, path) else {
                self.stats.failures += 1;
                self.atlas.abandon_population(key);
                return None;
            };

            let entry = draw.entry;
            self.pending.push(draw);
            request.image = Some(entry);
            self.stats.populates += 1;
            entry
        };
        Some((entry, self.atlas.page_texture(entry.page_index)?))
    }

    pub fn rasterize(&mut self, device: &P::Device) -> Result<(), &'static str> {
        if self.pending.is_empty() {
            return Ok(());
        }

        let mut passes = Vec::new();
        for (page, group) in GlyphDraw::by_page(&mut self.pending) {
            let mut pass = GlyphPass::<P> {
                page: self
                    .atlas
                    .page_handle(page)
                    .ok_or("Missing glyph atlas page")?,
                clear: self.atlas.first_pass(page, group.len()),
                instances: Vec::with_capacity(group.len()),
                draws: Vec::new(),
            };
            for draw in group {
                let (buffer, start) = &draw.path;
                let [u, v, right, bottom] = draw.entry.uv;
                let index = pass.instances.len() as u32;
                pass.instances.push(GlyphInstance {
                    clip: [u, v, right, bottom].map(|x| x * 2.0 - 1.0),
                    bounds: draw.entry.font_bounds,
                    start: *start,
                });
                if let Some((last, range)) = pass.draws.last_mut()
                    && P::same_buffer(last, buffer)
                {
                    range.end += 1;
                } else {
                    pass.draws.push((buffer, index..index + 1));
                }
            }
            passes.push(pass);
        }

        P::rasterize(device, &passes)?;
        self.pending.clear();
        Ok(())
    }
}
