//! Retain uploaded path coverage by immutable asset or Plot identity for one device.

use std::{
    collections::{HashMap, hash_map::Entry},
    sync::{Arc, Weak},
};

use ipp_core::{
    services::asset_management::{
        AssetKey,
        formats::{
            drawing::{DrawingLayer, FillRule},
            font::FontGlyph,
            quadratic::QuadraticContour,
        },
    },
    systems::plot::PlotPath,
};

use crate::{
    glyph_atlas::{GlyphAtlasEntry, GlyphDevice, GlyphKey},
    glyph_images::{GlyphImages, GlyphPass, GlyphStatistics},
    paths::{PathError, PathRecords},
};

/// Backend-owned, append-only storage. Previously returned ranges must remain
/// valid while referenced by a path or a submitted draw.
pub trait PathPages: Default {
    /// Device that owns the pages.
    type Device;
    /// Retained binding for a page or dedicated allocation.
    type Buffer: Clone;
    /// R8 render targets for frequently drawn text.
    type GlyphPages: GlyphDevice<Context = Self::Device, Texture = Self::Buffer> + Default;

    /// Adjacent glyphs sharing a path buffer can be instanced together.
    fn same_buffer(a: &Self::Buffer, b: &Self::Buffer) -> bool;

    /// Submit all coverage producers before the frame that samples their pages.
    fn rasterize(device: &Self::Device, passes: &[GlyphPass<'_, Self>])
    -> Result<(), &'static str>;

    /// Return the binding and first record, or fail without publishing a range.
    fn upload(
        &mut self,
        device: &Self::Device,
        records: &[[f32; 4]],
    ) -> Option<(Self::Buffer, u32)>;
}

/// Append-only storage for the Metal and WebGPU coverage tables. A path
/// retains its binding independently of the cursor and any later rollover.
pub struct PathPage<T> {
    current: Option<T>,
    next_record: usize,
}

impl<T> Default for PathPage<T> {
    fn default() -> Self {
        Self {
            current: None,
            next_record: 0,
        }
    }
}

impl<T> PathPage<T> {
    /// Append to a disjoint range, committing the cursor only on success.
    /// The device limit is in float4 records and is fixed for this cache.
    /// A larger path uses a dedicated allocation without displacing the page.
    pub fn append<B>(
        &mut self,
        count: usize,
        limit: usize,
        allocate: impl FnOnce(usize) -> Option<T>,
        write: impl FnOnce(&T, usize) -> Option<B>,
        dedicated: impl FnOnce() -> Option<B>,
    ) -> Option<(B, u32)> {
        const PAGE_RECORDS: usize = 64 * 1024;

        if count == 0 || count > limit {
            return None;
        }
        let capacity = PAGE_RECORDS.min(limit);
        if count > capacity {
            return Some((dedicated()?, 0));
        }

        if self.current.is_none() || self.next_record + count > capacity {
            self.current = Some(allocate(capacity)?);
            self.next_record = 0;
        }
        let start = self.next_record;
        let binding = write(self.current.as_ref()?, start)?;
        self.next_record += count;
        Some((binding, start as u32))
    }
}

/// An immutable coverage range and its drawing parameters.
pub struct UploadedPath<B> {
    /// Device-owned coverage table.
    pub buffer: B,
    /// First record within the bound table.
    pub start: u32,
    /// Local left, top, right and bottom bounds.
    pub bounds: [f32; 4],
    /// Coverage mode selected by the primitive and fill rule.
    pub mode: f32,
    /// Half-width for a stroked path.
    pub radius: f32,
}

struct CachedPath<B> {
    // Only an empty shape may be retained without a binding.
    path: Option<UploadedPath<B>>,
    last_frame: u64,
}

impl<B> CachedPath<B> {
    fn new<P: PathPages<Buffer = B>>(
        records: Option<PathRecords>,
        pages: &mut P,
        device: &P::Device,
        frame: u64,
    ) -> Result<Self, PathError> {
        let path = if let Some(data) = records {
            let (buffer, start) = pages
                .upload(device, &data.records)
                .ok_or(PathError::Upload)?;

            Some(UploadedPath {
                buffer,
                start,
                bounds: data.bounds,
                mode: data.mode,
                radius: data.radius,
            })
        } else {
            None
        };

        Ok(Self {
            path,
            last_frame: frame,
        })
    }

    fn touch(&mut self, frame: u64) -> Option<&UploadedPath<B>> {
        self.last_frame = frame;
        self.path.as_ref()
    }
}

struct CachedPlot<B> {
    // Keep the address reserved while it is a key, without retaining its geometry.
    owner: Weak<PlotPath>,
    item: CachedPath<B>,
}

/// Per-device coverage cache. Empty geometry is a successful no-op. An upload
/// error leaves the entry vacant so the next draw can retry.
pub struct PathCache<P: PathPages> {
    assets: HashMap<(AssetKey, u32), CachedPath<P::Buffer>>,
    plots: HashMap<usize, CachedPlot<P::Buffer>>,
    frame: u64,
    glyphs: GlyphImages<P>,
    asset_pages: P,
    plot_pages: P,
}

impl<P: PathPages> Default for PathCache<P> {
    fn default() -> Self {
        Self {
            assets: HashMap::new(),
            plots: HashMap::new(),
            frame: 0,
            glyphs: GlyphImages::default(),
            asset_pages: P::default(),
            plot_pages: P::default(),
        }
    }
}

impl<P: PathPages> PathCache<P> {
    /// Compare before and after a draw to avoid retaining a first-use analytic
    /// image across the next presentation, when it can switch to coverage.
    pub fn first_glyph_draws(&self) -> usize {
        self.glyphs.first_draws
    }

    /// Consume retirement counts after preparing all draws in the frame.
    pub fn glyph_statistics(&mut self) -> GlyphStatistics {
        self.glyphs.statistics()
    }

    /// Advance the retention window once before composing the frame.
    pub fn next_frame(&mut self) {
        self.glyphs.next_frame();
        self.frame = self.frame.saturating_add(1);
        if self.frame.is_multiple_of(60) {
            self.assets
                .retain(|_, item| self.frame - item.last_frame <= 120);
            self.plots.retain(|_, plot| {
                plot.owner.strong_count() > 0 && self.frame - plot.item.last_frame <= 120
            });

            // The cursors hold the last page even after eviction drops the
            // last path binding. Submitted commands retain their own storage.
            if self.assets.is_empty() {
                self.asset_pages = P::default();
            }
            if self.plots.is_empty() {
                self.plot_pages = P::default();
            }
        }
    }

    /// Keep the previous frame's glyphs in demand when replaying its entire
    /// prepared Canvas. No new paths or atlas work are needed.
    pub fn replay_glyphs(&mut self) {
        self.glyphs.replay();
    }

    /// Populate reused glyphs once after preparation and before queueing Canvas commands.
    pub fn rasterize_glyphs(&mut self, device: &P::Device) -> Result<(), &'static str> {
        self.glyphs.rasterize(device)
    }

    pub(crate) fn glyph_image(
        &mut self,
        device: &P::Device,
        key: GlyphKey,
        glyph: &FontGlyph,
        units: u32,
    ) -> Option<(GlyphAtlasEntry, &P::Buffer)> {
        self.glyphs.resolve(device, key, glyph, units, || {
            let path = self
                .assets
                .get_mut(&(key.font_key, key.glyph_id))?
                .touch(self.frame)?;
            Some((path.buffer.clone(), path.start))
        })
    }

    /// Resolve a glyph outline, including empty spacing glyphs.
    pub fn glyph(
        &mut self,
        device: &P::Device,
        key: AssetKey,
        glyph: u32,
        contours: &[QuadraticContour],
    ) -> Result<Option<&UploadedPath<P::Buffer>>, PathError> {
        self.asset(device, (key, glyph), contours, FillRule::NonZero)
    }

    /// Resolve one drawing layer in source order.
    pub fn drawing(
        &mut self,
        device: &P::Device,
        key: AssetKey,
        layer: u32,
        drawing: &DrawingLayer,
    ) -> Result<Option<&UploadedPath<P::Buffer>>, PathError> {
        self.asset(device, (key, layer), &drawing.contours, drawing.fill_rule)
    }

    fn asset(
        &mut self,
        device: &P::Device,
        key: (AssetKey, u32),
        contours: &[QuadraticContour],
        fill_rule: FillRule,
    ) -> Result<Option<&UploadedPath<P::Buffer>>, PathError> {
        let item = match self.assets.entry(key) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(CachedPath::new(
                PathRecords::contours(contours, fill_rule)?,
                &mut self.asset_pages,
                device,
                self.frame,
            )?),
        };

        Ok(item.touch(self.frame))
    }

    /// Resolve a published Plot path by its immutable allocation identity.
    pub fn plot(
        &mut self,
        device: &P::Device,
        plot: &Arc<PlotPath>,
    ) -> Result<Option<&UploadedPath<P::Buffer>>, PathError> {
        let cached = match self.plots.entry(Arc::as_ptr(plot) as usize) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let records = PathRecords::plot(plot)?;
                if records.is_none() && !plot.is_empty() {
                    return Err(PathError::InvalidGeometry);
                }

                entry.insert(CachedPlot {
                    owner: Arc::downgrade(plot),
                    item: CachedPath::new(records, &mut self.plot_pages, device, self.frame)?,
                })
            }
        };

        Ok(cached.item.touch(self.frame))
    }
}

#[cfg(test)]
#[path = "path_cache_tests.rs"]
mod tests;
