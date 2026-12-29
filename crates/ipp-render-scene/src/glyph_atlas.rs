//! Device-local glyph coverage pages, resolution bands and demand accounting.
//! All renderers use the same key, admission, padding, eviction and retry policy.

use ipp_core::services::asset_management::AssetKey;
use std::collections::{BTreeMap, HashMap};

/// The renderer supplies page ownership. Rasterized texels and retained draw
/// references belong to the device that created them.
pub trait GlyphDevice {
    /// Borrowed device context, or unit for devices held by the adapter.
    type Context;
    /// Storage kept alive by the atlas.
    type GlyphAtlasPage;
    /// Binding read by Canvas draws.
    type Texture;
    /// Recoverable allocation or device loss.
    type Error;

    /// Allocate an empty, single-channel page of [`ATLAS_PAGE_SIZE`] squared.
    fn create(&self, context: &Self::Context) -> Result<Self::GlyphAtlasPage, Self::Error>;

    /// Release the atlas reference. Submitted work may still retain the resource.
    fn delete(&self, page: Self::GlyphAtlasPage) {
        drop(page);
    }

    /// Return the sampling binding.
    fn glyph_atlas_texture(page: &Self::GlyphAtlasPage) -> &Self::Texture;

    /// Convert a layout or capacity failure.
    fn error(message: &'static str) -> Self::Error;
}

/// Page width and height in texels for each atlas page texture.
pub const ATLAS_PAGE_SIZE: u32 = 512;

/// Bytes per atlas texel: pages store single-channel R8 coverage.
pub const ATLAS_BYTES_PER_TEXEL: usize = 1;

/// Glyph coverage entries one frame populates at most; later misses wait a frame.
pub const MAX_POPULATES_PER_FRAME: usize = 512;

// A stream of unrelated Unicode characters must not grow admission history indefinitely.
const MAX_SIGHTINGS: usize = 8192;

/// Host frames a glyph waits after its first failed population.
pub const POPULATE_RETRY_FRAMES: u64 = 4;

/// Each further failure doubles the wait, at most this many times.
pub const MAX_POPULATE_RETRY_DOUBLINGS: u32 = 8;

/// Supported discrete resolution bands (nominal pixel heights per em).
pub const RESOLUTION_BANDS: [u16; 5] = [16, 24, 32, 48, 64];

/// Texels that a stored glyph needs for each pixel it covers on the screen. Its picture
/// does not lie on the pixel grid, so with fewer texels linear sampling widens every edge
/// and letters look blurry. Text for which no band has enough draws its curves instead.
pub const ATLAS_DENSITY: f32 = 2.0;

/// Texels per pixel up to which a stored glyph can be sampled without leaving texels out.
/// Shaders take the mean of four linear samples a half pixel apart, two texels wide each.
pub const ATLAS_MAX_DENSITY: f32 = 4.0;

/// How far below the range of its band text may shrink before it takes a smaller one.
/// Text that grows never keeps a band without [`ATLAS_DENSITY`].
pub const BAND_HYSTERESIS: f32 = 0.1;

/// Blank texels around a stored glyph: half a pixel at [`ATLAS_MAX_DENSITY`], so the quad
/// covers every pixel that the glyph touches.
pub const GLYPH_PADDING: f32 = ATLAS_MAX_DENSITY / 2.0;

/// Bounds of the shared glyph atlas, owned by the renderer.
///
/// Production uses [`Self::DEFAULT`]. A 512-texel page
/// fits every WebGL 2 and GLES 3 texture limit, so the page budget is a documented
/// heuristic rather than a device query. Hosts do not configure it; `instrumentation`
/// builds may override it for tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphAtlasLimits {
    /// Resident page budget, at least one. Allocation beyond it reclaims idle pages first.
    pub max_pages: usize,
    /// Host frames a page without demand stays resident before it retires, however
    /// many Worlds publish glyph demand in each frame.
    pub idle_page_frames: u64,
}

impl GlyphAtlasLimits {
    /// Four pages (1 MiB of coverage); an idle page retires after about ten seconds of
    /// Host frames at 60 Hz.
    pub const DEFAULT: Self = Self {
        max_pages: 4,
        idle_page_frames: 600,
    };
}

impl Default for GlyphAtlasLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Select the resolution band for the projected size of an em in pixels, see
/// [`projected_em`], keeping `current` with hysteresis.
///
/// This is the smallest band with [`ATLAS_DENSITY`]. Text that is so large on the screen
/// that none has it gets `None`, and its curves are drawn directly. So does text too small
/// for [`ATLAS_MAX_DENSITY`]. Text that shrinks keeps its band for a little longer.
pub fn select_resolution_band(pixels: f32, current: Option<u16>) -> Option<u16> {
    let index = RESOLUTION_BANDS
        .iter()
        .position(|&band| pixels <= sharp_size(band))?;
    // Text below the range of its band, by no more than the hysteresis, keeps the band.
    let shrunk = pixels / (1.0 - BAND_HYSTERESIS);
    if let Some(band) = current
        && let Some(held) = RESOLUTION_BANDS.iter().position(|&value| value == band)
        && held >= index
        && shrunk >= smallest_size(held)
    {
        return Some(band);
    }

    (pixels >= smallest_size(0)).then_some(RESOLUTION_BANDS[index])
}

/// The largest projected em at which `band` still has [`ATLAS_DENSITY`].
fn sharp_size(band: u16) -> f32 {
    f32::from(band) / ATLAS_DENSITY
}

/// The projected em from which on the band at `index` is the smallest that is sharp.
fn smallest_size(index: usize) -> f32 {
    match index.checked_sub(1) {
        Some(below) => sharp_size(RESOLUTION_BANDS[below]),
        None => f32::from(RESOLUTION_BANDS[0]) / ATLAS_MAX_DENSITY,
    }
}

/// Pixels that an em at `position` covers on the screen: the longer of its two sides,
/// `em` wide and high in the text's own units, through the final transform. A panel seen
/// at a grazing angle is short along one axis and still needs its density along the other.
/// Homogeneous division is required for perspective and oblique panels. Not a number if
/// the em reaches behind the camera.
pub fn projected_em(
    mvp: &[f32; 16],
    position: [f32; 2],
    em: [f32; 2],
    viewport: (u32, u32),
) -> f32 {
    longer_side(position, em, |[x, y]| {
        let w = mvp[3] * x + mvp[7] * y + mvp[15];
        (w.is_finite() && w > 0.0).then(|| {
            [
                (mvp[0] * x + mvp[4] * y + mvp[12]) / w * viewport.0 as f32 * 0.5,
                (mvp[1] * x + mvp[5] * y + mvp[13]) / w * viewport.1 as f32 * 0.5,
            ]
        })
    })
}

/// The longer side of the em at `position` after `project` has put its corners in pixels.
pub(crate) fn longer_side(
    [x, y]: [f32; 2],
    em: [f32; 2],
    project: impl Fn([f32; 2]) -> Option<[f32; 2]>,
) -> f32 {
    let (Some(a), Some(b), Some(c)) = (
        project([x, y]),
        project([x + em[0], y]),
        project([x, y + em[1]]),
    ) else {
        return f32::NAN;
    };
    let length = |to: [f32; 2]| (to[0] - a[0]).hypot(to[1] - a[1]);
    length(b).max(length(c))
}

/// Delay before a glyph whose population failed may be attempted again.
#[derive(Clone, Copy, Debug, Default)]
struct GlyphPopulationBackoff {
    retry_frame: u64,
    failures: u32,
}

/// Cache identity for a single cached glyph coverage entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GlyphKey {
    /// Ready font asset incarnation (slot plus generation).
    pub font_key: AssetKey,
    /// Original font glyph identifier.
    pub glyph_id: u32,
    /// Rasterization resolution band.
    pub resolution_band: u16,
}

/// Metadata and normalized atlas coordinates for a cached glyph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphAtlasEntry {
    /// Atlas page index owning this entry's texture.
    pub page_index: usize,
    /// Normalized UV bounds `[u0, v0, u1, v1]` within the atlas page texture.
    pub uv: [f32; 4],
    /// Rasterized pixel dimensions `[width, height]`.
    pub pixel_size: [u32; 2],
    /// Font unit bounds in the rasterizer’s coordinate system, including antialias padding.
    pub font_bounds: [f32; 4],
}

/// A font outline aligned with whole texels, with blank ones around it for antialiasing.
pub struct GlyphRaster {
    key: GlyphKey,
    scale: f32,
    bounds: [f32; 4],
    size: [u32; 2],
}

impl GlyphRaster {
    /// Use the same grid for GPU rasterization and sampling the resulting image.
    pub fn new(key: GlyphKey, bounds: [f32; 4], units: u32) -> Self {
        let scale = f32::from(key.resolution_band) / units as f32;
        let bounds = [
            ((bounds[0] * scale).floor() - GLYPH_PADDING) / scale,
            ((bounds[1] * scale).floor() - GLYPH_PADDING) / scale,
            ((bounds[2] * scale).ceil() + GLYPH_PADDING) / scale,
            ((bounds[3] * scale).ceil() + GLYPH_PADDING) / scale,
        ];
        let size = std::array::from_fn(|i| ((bounds[i + 2] - bounds[i]) * scale).round() as u32);
        Self {
            key,
            scale,
            bounds,
            size,
        }
    }

    pub(crate) fn pixels(&self) -> Option<usize> {
        (self.size[0] as usize).checked_mul(self.size[1] as usize)
    }

    /// Reserve a disjoint render target rectangle for this device's analytic path.
    pub fn plan<D: GlyphDevice, P>(
        self,
        atlas: &mut GlyphAtlas<D>,
        device: &D::Context,
        path: P,
    ) -> Result<GlyphDraw<P>, D::Error> {
        let [w, h] = self.size;
        let ([x, y], _, entry) = atlas.allocate_slot(device, self.key, w, h, self.bounds)?;
        Ok(GlyphDraw {
            key: self.key,
            entry,
            path,
            scale: self.scale,
            rect: [x, y, x + w, y + h].map(|v| v as f32),
        })
    }
}

/// One analytic draw into an R8 page. The path binding belongs to the backend.
pub struct GlyphDraw<P> {
    /// Used to discard the reservation if encoding fails.
    pub key: GlyphKey,
    /// Sampling bounds in the same coordinate system as the outline.
    pub entry: GlyphAtlasEntry,
    /// Device-specific curve records.
    pub path: P,
    /// Top-left pixel rectangle, excluding the transparent guard.
    pub rect: [f32; 4],
    scale: f32,
}

impl<P> GlyphDraw<P> {
    /// Translation and scale for a shader that maps font coordinates into page pixels.
    pub fn placement(&self) -> [f32; 4] {
        let [x, y, ..] = self.entry.font_bounds;
        [
            self.rect[0] - x * self.scale,
            self.rect[1] - y * self.scale,
            self.scale,
            self.scale,
        ]
    }

    /// Bind each page once while preserving submission order within a page.
    pub fn by_page(draws: &mut [Self]) -> impl Iterator<Item = (usize, &[Self])> {
        draws.sort_by_key(|draw| draw.entry.page_index);
        draws
            .chunk_by(|a, b| a.entry.page_index == b.entry.page_index)
            .map(|group| (group[0].entry.page_index, group))
    }
}

/// One atlas page: its texture, shelf-packing state and demand accounting.
struct AtlasPage<D: GlyphDevice> {
    /// Context-owned texture and framebuffer; `None` after context loss until an
    /// entry on the page is repopulated.
    handle: Option<D::GlyphAtlasPage>,
    current_x: u32,
    current_y: u32,
    row_height: u32,
    /// Entries allocated on this page.
    entries: usize,
    /// Entries on this page that at least one text run demands.
    demanded: usize,
    /// Host frame at which the page last had no demanded entry.
    idle_since: u64,
}

impl<D: GlyphDevice> AtlasPage<D> {
    fn new(handle: D::GlyphAtlasPage, frame: u64) -> Self {
        Self {
            handle: Some(handle),
            current_x: 0,
            current_y: 0,
            row_height: 0,
            entries: 0,
            demanded: 0,
            idle_since: frame,
        }
    }

    /// Allocate a padded slot of `slot_width x slot_height` on this page.
    fn allocate(&mut self, slot_width: u32, slot_height: u32) -> Option<[u32; 2]> {
        if slot_width > ATLAS_PAGE_SIZE || slot_height > ATLAS_PAGE_SIZE {
            return None;
        }

        if self.current_x + slot_width > ATLAS_PAGE_SIZE {
            self.current_x = 0;
            self.current_y += self.row_height;
            self.row_height = 0;
        }

        if self.current_y + slot_height > ATLAS_PAGE_SIZE {
            return None;
        }

        let pos = [self.current_x, self.current_y];
        self.current_x += slot_width;
        self.row_height = self.row_height.max(slot_height);
        Some(pos)
    }

    /// Entries no run demands; pressure reclaims the page holding the most.
    fn stale_entries(&self) -> usize {
        self.entries - self.demanded
    }
}

/// One allocated atlas slot.
struct AtlasSlot {
    entry: GlyphAtlasEntry,
    /// Whether the page texture holds this entry's coverage. Context loss keeps the
    /// slot and clears this until recovery repopulates it.
    populated: bool,
}

/// Renderer-owned shared glyph coverage atlas.
pub struct GlyphAtlas<D: GlyphDevice> {
    device: D,
    sightings: HashMap<GlyphKey, u64>,
    limits: GlyphAtlasLimits,
    pages: BTreeMap<usize, AtlasPage<D>>,
    next_page: usize,
    entries: BTreeMap<GlyphKey, AtlasSlot>,
    /// Text runs demanding each entry, across every World.
    demand: BTreeMap<GlyphKey, u32>,
    /// Host frames begun, the clock of idle retirement and population back-off.
    frame: u64,
    /// Advances whenever resident entries are removed, invalidating residency checks.
    residency_generation: u64,
    needs_reclaim: bool,
    /// Pages holding a texture, maintained where textures are created and released.
    resident_pages: u32,
    retired_pages: u32,
    population_backoff: BTreeMap<GlyphKey, GlyphPopulationBackoff>,
}

impl<D: GlyphDevice> GlyphAtlas<D> {
    /// Create an empty glyph atlas bound to the given render device.
    pub fn new(device: D) -> Self {
        Self {
            device,
            sightings: HashMap::new(),
            limits: GlyphAtlasLimits::DEFAULT,
            pages: BTreeMap::new(),
            next_page: 0,
            entries: BTreeMap::new(),
            demand: BTreeMap::new(),
            frame: 0,
            residency_generation: 0,
            needs_reclaim: false,
            resident_pages: 0,
            retired_pages: 0,
            population_backoff: BTreeMap::new(),
        }
    }

    /// Replace the renderer-owned atlas bounds for testing. A lowered page budget
    /// applies at the next publication.
    pub fn set_limits(&mut self, limits: GlyphAtlasLimits) {
        self.limits = GlyphAtlasLimits {
            max_pages: limits.max_pages.max(1),
            ..limits
        };
    }

    /// Release all atlas pages, entries and demand.
    pub fn clear(&mut self) {
        for (_, page) in std::mem::take(&mut self.pages) {
            if let Some(handle) = page.handle {
                self.device.delete(handle);
            }
        }
        self.resident_pages = 0;
        self.sightings.clear();
        self.entries.clear();
        self.demand.clear();
        self.population_backoff.clear();
        self.needs_reclaim = false;
        self.residency_generation = self.residency_generation.wrapping_add(1);
    }

    /// Release page textures before the graphics context goes away.
    ///
    /// Slots, demand and back-off survive, so recovery repopulates each demanded entry
    /// into its original slot. Until then no entry is resident.
    pub fn release_context(&mut self) {
        for page in self.pages.values_mut() {
            if let Some(handle) = page.handle.take() {
                self.device.delete(handle);
            }
        }
        self.resident_pages = 0;
        for slot in self.entries.values_mut() {
            slot.populated = false;
        }
        self.residency_generation = self.residency_generation.wrapping_add(1);
    }

    /// Add one run's reference to each of `keys`, which holds no key twice.
    pub fn acquire(&mut self, keys: &[GlyphKey]) {
        for key in keys {
            let count = self.demand.entry(*key).or_default();
            *count += 1;
            if *count > 1 {
                continue;
            }

            if let Some(slot) = self.entries.get(key)
                && let Some(page) = self.pages.get_mut(&slot.entry.page_index)
            {
                page.demanded += 1;
            }
        }
    }

    /// Remove one run's reference to each of `keys`, which holds no key twice.
    pub fn release(&mut self, keys: &[GlyphKey]) {
        for key in keys {
            let Some(count) = self.demand.get_mut(key) else {
                continue;
            };
            *count -= 1;
            if *count > 0 {
                continue;
            }

            self.demand.remove(key);
            self.population_backoff.remove(key);
            if let Some(slot) = self.entries.get(key)
                && let Some(page) = self.pages.get_mut(&slot.entry.page_index)
            {
                page.demanded -= 1;
                if page.demanded == 0 {
                    page.idle_since = self.frame;
                }
            }
        }
    }

    /// Current Host frame for shared font allocation retries.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// Start one Host frame before any World publishes demand in it.
    ///
    /// Advances the back-off and idle clocks once, however many Worlds publish in the
    /// frame, and retires pages idle for the configured number of frames.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        if self.frame.is_multiple_of(60) {
            self.sightings.retain(|_, seen| self.frame - *seen <= 120);
        }

        let expired: Vec<usize> = self
            .pages
            .iter()
            .filter(|(_, page)| {
                page.demanded == 0 && self.frame - page.idle_since >= self.limits.idle_page_frames
            })
            .map(|(&id, _)| id)
            .collect();
        for id in expired {
            self.retire_page(id);
        }
    }

    /// Start one World's demand publication before its runs check residency.
    ///
    /// Answers pressure recorded by a failed allocation and applies a lowered page
    /// budget. The clocks advance only in [`Self::begin_frame`].
    pub fn begin_publication(&mut self) {
        if std::mem::take(&mut self.needs_reclaim)
            && let Some(id) = self.idle_page().or_else(|| self.most_stale_page())
        {
            self.retire_page(id);
        }

        while self.pages.len() > self.limits.max_pages {
            let fewest_demanded = self
                .pages
                .iter()
                .min_by_key(|&(&id, page)| (page.demanded, std::cmp::Reverse(id)))
                .map(|(&id, _)| id);
            let Some(id) = self.idle_page().or(fewest_demanded) else {
                break;
            };
            self.retire_page(id);
        }

        // Back-off matters only while a glyph stays demanded and unpopulated.
        self.population_backoff.retain(|key, _| {
            self.demand.contains_key(key)
                && !self.entries.get(key).is_some_and(|slot| slot.populated)
        });
    }

    /// Release every page once no World demands any glyph.
    pub fn release_if_unused(&mut self) {
        if !self.demand.is_empty() {
            return;
        }

        let pages: Vec<usize> = self.pages.keys().copied().collect();
        for id in pages {
            self.retire_page(id);
        }
    }

    /// The page without demand that has been idle longest.
    fn idle_page(&self) -> Option<usize> {
        self.pages
            .iter()
            .filter(|(_, page)| page.demanded == 0)
            .min_by_key(|&(&id, page)| (page.idle_since, id))
            .map(|(&id, _)| id)
    }

    /// The partially live page holding the most entries no run demands.
    fn most_stale_page(&self) -> Option<usize> {
        self.pages
            .iter()
            .filter(|(_, page)| page.stale_entries() > 0)
            .max_by_key(|&(&id, page)| (page.stale_entries(), std::cmp::Reverse(id)))
            .map(|(&id, _)| id)
    }

    /// Invalidate all entries on a retired device page.
    pub fn retire_page(&mut self, id: usize) {
        let Some(page) = self.pages.remove(&id) else {
            return;
        };

        // Zooming out of the supported range can retire every page. Returning
        // to the same scale is still reuse, even if its image must be rebuilt.
        self.entries.retain(|key, slot| {
            if slot.entry.page_index != id {
                return true;
            }
            if self.sightings.len() < MAX_SIGHTINGS {
                self.sightings.insert(*key, self.frame.saturating_sub(1));
            }
            false
        });
        self.residency_generation = self.residency_generation.wrapping_add(1);
        self.retired_pages += 1;
        if let Some(handle) = page.handle {
            self.resident_pages -= 1;
            self.device.delete(handle);
        }
    }

    /// Number of atlas pages holding a resident texture.
    pub fn page_count(&self) -> u32 {
        self.resident_pages
    }

    /// Total resident bytes occupied by atlas page textures (R8 coverage).
    pub fn resident_bytes(&self) -> usize {
        self.page_count() as usize
            * (ATLAS_PAGE_SIZE as usize * ATLAS_PAGE_SIZE as usize * ATLAS_BYTES_PER_TEXEL)
    }

    /// Pages retired since the last call, by idle expiry, pressure or lost demand.
    pub fn take_retired_pages(&mut self) -> u32 {
        std::mem::take(&mut self.retired_pages)
    }

    /// Advances whenever resident entries are removed; equal values mean every entry
    /// resident at the earlier check is still resident.
    pub fn residency_generation(&self) -> u64 {
        self.residency_generation
    }

    /// Admit a miss only after a different submitted frame has requested this key.
    /// Multiple passes, views and repeated letters within one frame count once.
    /// A lost texture or a failed rasterization already passed admission.
    pub fn reused(&mut self, key: GlyphKey) -> bool {
        if self.entries.contains_key(&key) || self.population_backoff.contains_key(&key) {
            return true;
        }

        if let Some(first) = self.sightings.get(&key) {
            return *first != self.frame;
        }

        if self.sightings.len() < MAX_SIGHTINGS {
            self.sightings.insert(key, self.frame);
        }
        false
    }

    /// Number of retained runs that still reference this glyph.
    pub fn demand_count(&self, key: GlyphKey) -> u32 {
        self.demand.get(&key).copied().unwrap_or(0)
    }

    /// Look up a resident glyph entry.
    pub fn get(&self, key: &GlyphKey) -> Option<&GlyphAtlasEntry> {
        self.entries
            .get(key)
            .filter(|slot| slot.populated)
            .map(|slot| &slot.entry)
    }

    /// Whether a page still holds its texture.
    pub fn has_page(&self, page_index: usize) -> bool {
        self.pages
            .get(&page_index)
            .is_some_and(|page| page.handle.is_some())
    }

    /// Discard an entry whose coverage was never written and delay its next population.
    ///
    /// Only the population that allocated an entry can fail it, before any retained run
    /// samples its UVs, so every other entry and retained batch stays valid.
    pub fn abandon_population(&mut self, key: GlyphKey) {
        self.discard_population(key);

        let backoff = self.population_backoff.entry(key).or_default();
        backoff.failures = backoff.failures.saturating_add(1);
        let doublings = (backoff.failures - 1).min(MAX_POPULATE_RETRY_DOUBLINGS);
        backoff.retry_frame = self.frame + (POPULATE_RETRY_FRAMES << doublings);
    }

    /// Discard an entry whose coverage was never written, without delaying a retry.
    pub fn discard_population(&mut self, key: GlyphKey) {
        let Some(slot) = self.entries.remove(&key) else {
            return;
        };

        // Preserve admission on context loss even if the pass never completed.
        self.population_backoff.entry(key).or_default();
        if let Some(page) = self.pages.get_mut(&slot.entry.page_index) {
            page.entries -= 1;
            if self.demand.contains_key(&key) {
                page.demanded -= 1;
                if page.demanded == 0 {
                    page.idle_since = self.frame;
                }
            }
        }
    }

    /// Whether a glyph whose population failed is still waiting to be retried.
    pub fn population_deferred(&self, key: &GlyphKey) -> bool {
        self.population_backoff
            .get(key)
            .is_some_and(|backoff| backoff.retry_frame > self.frame)
    }

    pub(crate) fn first_pass(&self, page: usize, draws: usize) -> bool {
        self.pages[&page].entries == draws
    }

    /// Borrow the underlying color texture of an atlas page for sampling.
    pub fn page_texture(&self, page_index: usize) -> Option<&D::Texture> {
        let handle = self.pages.get(&page_index)?.handle.as_ref()?;
        Some(D::glyph_atlas_texture(handle))
    }

    /// Allocate slot coordinates and UV mapping for a new glyph entry.
    ///
    /// The slot is allocated with a 1-pixel border on each side to prevent bilinear
    /// sampling bleed. When no page has room and the page budget is exhausted, the
    /// longest idle page retires; with no idle page the allocation fails and the next
    /// publication reclaims the most stale page. An entry kept through context loss
    /// returns its original slot, recreating its page texture when needed.
    pub fn allocate_slot(
        &mut self,
        context: &D::Context,
        key: GlyphKey,
        px_width: u32,
        px_height: u32,
        font_bounds: [f32; 4],
    ) -> Result<([u32; 2], usize, GlyphAtlasEntry), D::Error> {
        if px_width > ATLAS_PAGE_SIZE - 2 || px_height > ATLAS_PAGE_SIZE - 2 {
            return Err(D::error("glyph exceeds atlas page size"));
        }
        if let Some(slot) = self.entries.get(&key) {
            let entry = slot.entry;
            if !slot.populated {
                self.restore_page_texture(context, entry.page_index)?;
            }
            if let Some(slot) = self.entries.get_mut(&key) {
                slot.populated = true;
            }

            let x = (entry.uv[0] * ATLAS_PAGE_SIZE as f32).round() as u32;
            let y = ((1.0 - entry.uv[1]) * ATLAS_PAGE_SIZE as f32).round() as u32;
            return Ok(([x, y], entry.page_index, entry));
        }
        let slot_w = px_width + 2;
        let slot_h = px_height + 2;

        let existing = self
            .pages
            .iter_mut()
            .find_map(|(&index, page)| Some((index, page.allocate(slot_w, slot_h)?)));
        let (page_index, [slot_x, slot_y]) = match existing {
            Some((index, slot)) => {
                // A page kept through context loss regains its texture on first use.
                self.restore_page_texture(context, index)?;
                (index, slot)
            }
            None => {
                if self.pages.len() >= self.limits.max_pages {
                    let Some(idle) = self.idle_page() else {
                        self.needs_reclaim = true;
                        return Err(D::error("glyph atlas page capacity exceeded"));
                    };
                    self.retire_page(idle);
                }

                let handle = self.device.create(context)?;
                self.resident_pages += 1;
                let index = self.next_page;
                self.next_page += 1;
                let page = self
                    .pages
                    .entry(index)
                    .or_insert(AtlasPage::new(handle, self.frame));
                let slot = page
                    .allocate(slot_w, slot_h)
                    .ok_or_else(|| D::error("glyph exceeds atlas page size"))?;
                (index, slot)
            }
        };

        // 1-pixel border offset: content starts at [slot_x + 1, slot_y + 1]
        let content_x = slot_x + 1;
        let content_y = slot_y + 1;
        let dim = ATLAS_PAGE_SIZE as f32;
        let uv = [
            content_x as f32 / dim,
            1.0 - content_y as f32 / dim,
            (content_x + px_width) as f32 / dim,
            1.0 - (content_y + px_height) as f32 / dim,
        ];

        let entry = GlyphAtlasEntry {
            page_index,
            uv,
            pixel_size: [px_width, px_height],
            font_bounds,
        };

        if let Some(page) = self.pages.get_mut(&page_index) {
            page.entries += 1;
            if self.demand.contains_key(&key) {
                page.demanded += 1;
            }
        }
        self.sightings.remove(&key);
        self.entries.insert(
            key,
            AtlasSlot {
                entry,
                populated: true,
            },
        );
        Ok(([content_x, content_y], page_index, entry))
    }

    /// Recreate a page texture released by context loss.
    fn restore_page_texture(
        &mut self,
        context: &D::Context,
        page_index: usize,
    ) -> Result<(), D::Error> {
        let Some(page) = self.pages.get_mut(&page_index) else {
            return Err(D::error("glyph atlas page missing"));
        };
        if page.handle.is_none() {
            page.handle = Some(self.device.create(context)?);
            self.resident_pages += 1;
        }
        Ok(())
    }

    /// Access the raw page handle for drawing.
    pub fn page_handle(&self, page_index: usize) -> Option<&D::GlyphAtlasPage> {
        self.pages.get(&page_index)?.handle.as_ref()
    }
}

impl<D: GlyphDevice> Drop for GlyphAtlas<D> {
    fn drop(&mut self) {
        self.clear();
    }
}
