//! Retained text geometry batches and shared glyph coverage atlases.
//!
//! Repeated text quads sample coverage images from shared atlas pages. Entries are keyed
//! by font identity, glyph ID and resolution band. Each text run keeps its band with
//! hysteresis, so camera motion near a band threshold changes neither its entries nor its
//! retained geometry. Runs publish reference-counted demand before their World draws, and
//! the Service populates reused entries before its main pass. First sightings draw analytically.
//!
//! Pages without demand stay resident. They retire after a renderer-owned number of idle
//! Host frames, when allocation pressure needs their space, or all at once when no World
//! demands any glyph. Pressure reclaims a partially live page only when no idle
//! page remains. Retained batches check the pages they sample, so retiring one page
//! rebuilds only the runs that reference it. A glyph whose population fails backs off
//! for a number of Host frames before retrying; its text keeps the analytic path
//! meanwhile. Both clocks advance once per Host frame the renderer draws, however many
//! Worlds publish demand in it, so presenting many Canvases does not shorten them.
//!
//! Context loss releases page textures and retained batches but keeps the atlas layout,
//! demand and run bands. Recovery repopulates demanded entries into their original
//! slots, so recovered text samples the same coverage as before the loss.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use ipp_core::services::asset_management::AssetKey;
use ipp_core::systems::canvas::{CanvasClip, CanvasGlyph, CanvasPrimitiveId, CanvasPrimitiveStyle};

use super::box_records::clipped_bounds;
use super::records::GuiGlyphRecord;
use super::storage::{GuiPiece, GuiPieceKey, GuiPieceSource};
use super::surface_paint::SurfacePaint;
use crate::services::render::statistics::RenderFrameWork;
use crate::{RenderDevice, RenderError};

#[cfg(any(test, feature = "instrumentation"))]
pub use ipp_render_scene::glyph_atlas::GlyphAtlasLimits;
pub use ipp_render_scene::glyph_atlas::{
    ATLAS_PAGE_SIZE, GlyphKey, POPULATE_RETRY_FRAMES, projected_glyph_height,
};
use ipp_render_scene::glyph_atlas::{GlyphDevice, MAX_POPULATES_PER_FRAME, select_resolution_band};

pub type GlyphAtlas<D> = ipp_render_scene::glyph_atlas::GlyphAtlas<GlGlyphPages<D>>;

pub struct GlGlyphPages<D>(pub Rc<RefCell<D>>);

impl<D: RenderDevice> GlyphDevice for GlGlyphPages<D> {
    type Context = ();
    type GlyphAtlasPage = D::GlyphAtlasPage;
    type Texture = D::Texture;
    type Error = RenderError;

    fn create(&self, _: &()) -> Result<D::GlyphAtlasPage, RenderError> {
        self.0
            .borrow_mut()
            .create_glyph_atlas_page(ATLAS_PAGE_SIZE, ATLAS_PAGE_SIZE)
    }

    fn delete(&self, page: D::GlyphAtlasPage) {
        self.0.borrow_mut().delete_glyph_atlas_page(page);
    }

    fn glyph_atlas_texture(page: &D::GlyphAtlasPage) -> &D::Texture {
        D::glyph_atlas_texture(page)
    }

    fn error(message: &'static str) -> RenderError {
        RenderError::RenderDevice(message.into())
    }
}

/// Target time for glyph population across all outputs in a Host frame, in milliseconds.
pub const DEFAULT_POPULATE_BUDGET_MS: f64 = 2.0;

/// Native startup estimate, refined from measured passes during rendering.
#[cfg(not(target_arch = "wasm32"))]
const ESTIMATED_POPULATE_MS_PER_GLYPH: f64 = 0.005;

/// WebGL cost through the 32 px band, calibrated with hardware GPU timer queries.
/// Larger bands cost two units. See tests/performance/retained-gui.md.
#[cfg(any(test, target_arch = "wasm32"))]
const WEBGL_POPULATE_MS_PER_UNIT: f64 = 0.01;

/// Glyph quads one retained batch holds at most.
const MAX_BATCH_GLYPHS: usize = 256;

/// Test glyph paint against the effective clip before preparing any geometry.
pub fn glyph_intersects_clip(
    style: &CanvasPrimitiveStyle,
    glyph: &CanvasGlyph,
    bounds: [f32; 4],
    unit: f32,
    clip: CanvasClip,
) -> bool {
    let x = style.position[0] + glyph.position[0] * style.scale[0];
    let y = style.position[1] + glyph.position[1] * style.scale[1];
    let [x0, x1] = [
        x + bounds[0] * unit * style.scale[0],
        x + bounds[2] * unit * style.scale[0],
    ];
    let [y0, y1] = [
        y + bounds[1] * unit * style.scale[1],
        y + bounds[3] * unit * style.scale[1],
    ];
    x0.max(x1) > clip[0] && x0.min(x1) < clip[2] && y0.max(y1) > clip[1] && y0.min(y1) < clip[3]
}

/// Per-frame glyph population allowance from a time budget and a per-glyph cost.
///
/// A positive budget admits one missing entry even when its estimated cost
/// exceeds the entire budget. A zero budget leaves all missing glyphs analytic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphPopulationBudget {
    budget_ms: f64,
    #[cfg(not(target_arch = "wasm32"))]
    ms_per_glyph: f64,
}

impl Default for GlyphPopulationBudget {
    fn default() -> Self {
        Self {
            budget_ms: DEFAULT_POPULATE_BUDGET_MS,
            #[cfg(not(target_arch = "wasm32"))]
            ms_per_glyph: ESTIMATED_POPULATE_MS_PER_GLYPH,
        }
    }
}

impl GlyphPopulationBudget {
    /// Samples smaller than this many glyphs are dominated by fixed pass costs.
    #[cfg(not(target_arch = "wasm32"))]
    const MIN_SAMPLE_GLYPHS: usize = 8;

    /// Zero pauses population. An unbounded budget admits up to the per-frame cap.
    #[cfg(any(test, feature = "instrumentation"))]
    pub fn set_budget_ms(&mut self, budget_ms: f64) {
        self.budget_ms = if budget_ms.is_nan() {
            f64::INFINITY
        } else {
            budget_ms.max(0.0)
        };
    }

    /// Select work from the shared frame queue before any output starts a pass.
    pub fn take_queue(&self, frame: &mut GlyphFrameWork) -> Vec<GlyphKey> {
        #[cfg(target_arch = "wasm32")]
        {
            self.take_webgl_queue(frame)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let used = (frame.populates + frame.failures) as usize;
            frame.take_queue(self.allowance().saturating_sub(used))
        }
    }

    #[cfg(any(test, target_arch = "wasm32"))]
    fn take_webgl_queue(&self, frame: &mut GlyphFrameWork) -> Vec<GlyphKey> {
        let units = (self.budget_ms / WEBGL_POPULATE_MS_PER_UNIT) as usize;
        let used = (frame.populates + frame.failures) as usize;
        let mut allowed = 0;
        for key in frame
            .queue
            .iter()
            .take(MAX_POPULATES_PER_FRAME.saturating_sub(used))
        {
            let cost = if key.resolution_band > 32 {
                2
            } else {
                1
            };
            let first = frame.webgl_units == 0 && self.budget_ms > 0.0;
            if !first && frame.webgl_units + cost > units {
                break;
            }

            frame.webgl_units += cost;
            allowed += 1;
        }
        frame.take_queue(allowed)
    }

    /// Entries this frame may populate at the measured native cost.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn allowance(&self) -> usize {
        let covered = (self.budget_ms / self.ms_per_glyph) as usize;
        covered.clamp(usize::from(self.budget_ms > 0.0), MAX_POPULATES_PER_FRAME)
    }

    /// Fold one measured population pass into the per-glyph estimate.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn record(&mut self, glyphs: usize, elapsed_ms: f64) {
        // Keep adapting when a slow pass reduced the entire allowance below
        // the usual sample size. Short runs on an otherwise idle frame are noisy.
        let minimum_sample = self.allowance().clamp(1, Self::MIN_SAMPLE_GLYPHS);
        if glyphs < minimum_sample || !elapsed_ms.is_finite() || elapsed_ms < 0.0 {
            return;
        }

        let sample = (elapsed_ms / glyphs as f64).max(f64::MIN_POSITIVE);
        self.ms_per_glyph = 0.5 * self.ms_per_glyph + 0.5 * sample;
    }
}

/// Glyph atlas work one World frame found and performed.
#[derive(Debug, Default)]
pub struct GlyphFrameWork {
    #[cfg(any(test, target_arch = "wasm32"))]
    webgl_units: usize,
    queue: Vec<GlyphKey>,
    missing: BTreeSet<GlyphKey>,
    /// Distinct demanded entries found missing, including deferred ones.
    pub misses: u32,
    /// Entries rasterized into the atlas.
    pub populates: u32,
    /// Recoverable allocation or rasterization failures.
    pub failures: u32,
    /// Text runs whose demand was hashed again.
    pub hashes: u32,
}

impl GlyphFrameWork {
    /// Forget the previous frame's work.
    pub fn clear(&mut self) {
        self.queue.clear();
        self.missing.clear();
        #[cfg(any(test, target_arch = "wasm32"))]
        {
            self.webgl_units = 0;
        }
        self.misses = 0;
        self.populates = 0;
        self.failures = 0;
        self.hashes = 0;
    }

    /// Record a missing entry; queue it within the per-frame cap unless it backs off.
    fn miss(&mut self, atlas: &mut GlyphAtlas<impl RenderDevice>, key: GlyphKey) {
        if !self.missing.insert(key) {
            return;
        }

        self.misses += 1;
        if !atlas.reused(key) || atlas.population_deferred(&key) {
            return;
        }

        if self.queue.len() < MAX_POPULATES_PER_FRAME {
            self.queue.push(key);
        }
    }

    /// Take at most `allowance` queued entries, in the order their runs published
    /// their demand; the rest wait for a later frame.
    pub fn take_queue(&mut self, allowance: usize) -> Vec<GlyphKey> {
        let mut queue = std::mem::take(&mut self.queue);
        queue.truncate(allowance);

        queue
    }

    /// Return a consumed queue so its capacity serves later frames.
    pub fn restore_queue(&mut self, mut queue: Vec<GlyphKey>) {
        queue.clear();
        self.queue = queue;
    }

    /// Report this frame's work in the submission statistics.
    pub fn publish(&self, statistics: &mut crate::RenderStatistics) {
        statistics.glyph_misses = self.misses;
        statistics.glyph_populates = self.populates;
        statistics.glyph_population_failures = self.failures;
        statistics.gui_hashes = statistics.gui_hashes.saturating_add(self.hashes);
    }
}

/// Evaluated inputs of one text run, shared by demand publication and drawing.
#[derive(Clone, Copy, Debug)]
pub struct TextRun<'a> {
    /// Retained Surface key; a Canvas output uses [`CANVAS_SURFACE`](super::surface_paint::CANVAS_SURFACE).
    pub entity: ipp_core::EntityId,
    /// Evaluated style carrying the stable primitive identity.
    pub style: &'a CanvasPrimitiveStyle,
    /// Effective clip rectangle in Surface metres.
    pub clip: CanvasClip,
    /// Ready font asset incarnation.
    pub font_key: AssetKey,
    /// Metres per em.
    pub font_size: f32,
    /// Font units per em of the ready font.
    pub units_per_em: u32,
    /// Positioned glyphs in painter order.
    pub glyphs: &'a [CanvasGlyph],
}

impl TextRun<'_> {
    /// Hash the inputs that select demanded entries, then every input shaping records.
    fn hashes(&self, band: Option<u16>) -> (u64, u64) {
        let mut demand = std::collections::hash_map::DefaultHasher::new();
        let mut paint = std::collections::hash_map::DefaultHasher::new();

        demand.write_u64(self.font_key.to_u64());
        demand.write_u32(self.font_size.to_bits());
        demand.write_u32(self.units_per_em);
        band.hash(&mut demand);
        for coord in self
            .clip
            .iter()
            .chain(&self.style.position)
            .chain(&self.style.scale)
        {
            demand.write_u32(coord.to_bits());
        }
        for lane in self.style.color {
            paint.write_u32(lane.to_bits());
        }
        paint.write_u32(self.style.opacity.to_bits());

        for glyph in self.glyphs {
            demand.write_u32(glyph.glyph_id);
            demand.write_u32(glyph.position[0].to_bits());
            demand.write_u32(glyph.position[1].to_bits());
            match glyph.color {
                Some(color) => {
                    paint.write_u8(1);
                    for lane in color {
                        paint.write_u32(lane.to_bits());
                    }
                }
                None => paint.write_u8(0),
            }
        }

        let demand = demand.finish();
        paint.write_u64(demand);
        (demand, paint.finish())
    }
}

/// Retained glyph quads of one text run sampling one atlas page, in painter order.
#[derive(Default)]
struct RetainedGlyphBatch {
    records: Vec<GuiGlyphRecord>,
    /// Union of the quads within the run's clip, grown by one atlas texel for the
    /// [draw order](super::draw_order); `None` when none is visible.
    bounds: Option<[f32; 4]>,
    page_index: usize,
    /// Cache-unique identity of this content, changed by every rebuild.
    revision: u64,
}

/// One text run's band, published demand and retained batches.
struct RetainedGlyphRun {
    band: Option<u16>,
    demand_hash: Option<u64>,
    geometry_hash: u64,
    /// Paint revision and band the hashes were computed under.
    hashed: Option<(u64, Option<u16>)>,
    /// Sorted demanded entries.
    keys: Vec<GlyphKey>,
    /// Residency generation at which every demanded entry was resident.
    resident: Option<u64>,
    /// Publication that last showed this run.
    seen: u64,
    /// Geometry hash the batches were built from.
    built_hash: Option<u64>,
    batches: Vec<RetainedGlyphBatch>,
}

/// Text runs of one Surface.
struct RetainedGlyphSurface {
    runs: BTreeMap<CanvasPrimitiveId, RetainedGlyphRun>,
    /// Publication that last showed or kept this Surface.
    seen: u64,
    /// Runs shown by publication `seen`; `None` keeps every run of a culled Surface.
    shown: Option<usize>,
}

/// Renderer-owned retained text runs of one World: bands, atlas demand and the glyph
/// records their Surfaces' [GUI glyph storage](super::storage) draws.
#[derive(Default)]
pub struct GlyphBatchRenderCache {
    surfaces: BTreeMap<ipp_core::EntityId, RetainedGlyphSurface>,
    publication: u64,
    /// Last batch revision handed out.
    revision: u64,
    scratch_keys: Vec<GlyphKey>,
}

impl GlyphBatchRenderCache {
    /// Release every retained text run; demand belongs to the atlas.
    pub fn clear(&mut self) {
        self.surfaces.clear();
    }

    /// Discard retained quads before the graphics context goes away.
    ///
    /// Bands and published demand survive, so recovered runs keep their presentation
    /// quality and rebuild from entries repopulated into their original slots.
    pub fn release_context(&mut self) {
        for run in self
            .surfaces
            .values_mut()
            .flat_map(|surface| surface.runs.values_mut())
        {
            run.batches.clear();
            run.built_hash = None;
            run.resident = None;
        }
    }

    /// Release this World's demand from the atlas and every retained run.
    pub fn release_demand<D: RenderDevice>(&mut self, atlas: &mut GlyphAtlas<D>) {
        for surface in self.surfaces.values() {
            for run in surface.runs.values() {
                atlas.release(&run.keys);
            }
        }
        self.clear();
    }

    /// Start publishing this World's demand for one frame.
    pub fn begin_publication(&mut self) {
        self.publication += 1;
    }

    /// Keep a culled Surface's runs with their bands, demand and batches.
    pub fn keep_surface(&mut self, entity: ipp_core::EntityId) {
        if let Some(surface) = self.surfaces.get_mut(&entity) {
            surface.seen = self.publication;
            surface.shown = None;
        }
    }

    /// Keep a Surface whose cache image is reused, and record the entries its runs
    /// still miss, so population reaches text the image drew analytically and the
    /// image can refine to atlas text.
    pub fn keep_waiting_surface<D: RenderDevice>(
        &mut self,
        entity: ipp_core::EntityId,
        atlas: &mut GlyphAtlas<D>,
        work: &mut GlyphFrameWork,
    ) {
        self.keep_surface(entity);
        let Some(surface) = self.surfaces.get(&entity) else {
            return;
        };

        let generation = atlas.residency_generation();
        for run in surface.runs.values() {
            if run.band.is_none() || run.resident == Some(generation) {
                continue;
            }

            for key in &run.keys {
                if atlas.get(key).is_none() {
                    work.miss(atlas, *key);
                }
            }
        }
    }

    /// Publish one visible run's band and demand, recording entries missing from the atlas.
    ///
    /// `glyph_bounds` returns font-unit bounds for glyphs with coverage; other glyphs need
    /// no entry. Unchanged runs only hash their inputs, and not even that when the
    /// Surface's reusable `paint` revision and the band match their last hashes.
    #[allow(clippy::too_many_arguments)]
    pub fn publish_run<D: RenderDevice>(
        &mut self,
        atlas: &mut GlyphAtlas<D>,
        run: &TextRun<'_>,
        paint: SurfacePaint,
        projected_height: f32,
        glyph_bounds: impl Fn(u32) -> Option<[f32; 4]>,
        work: &mut GlyphFrameWork,
    ) {
        let publication = self.publication;
        let surface = self
            .surfaces
            .entry(run.entity)
            .or_insert_with(|| RetainedGlyphSurface {
                runs: BTreeMap::new(),
                seen: publication,
                shown: Some(0),
            });
        if surface.seen != publication {
            surface.seen = publication;
            surface.shown = Some(0);
        }

        let record = surface
            .runs
            .entry(run.style.identity)
            .or_insert_with(empty_run);
        if record.seen != publication {
            record.seen = publication;
            surface.shown = surface.shown.map(|shown| shown + 1);
        }

        record.band = select_resolution_band(projected_height, record.band);
        let hashed = record
            .hashed
            .is_some_and(|(revision, band)| paint.reuses(revision) && band == record.band);
        let demand_hash = if hashed {
            record.demand_hash
        } else {
            work.hashes += 1;
            let (demand_hash, geometry_hash) = run.hashes(record.band);
            record.geometry_hash = geometry_hash;
            Some(demand_hash)
        };
        record.hashed = Some((paint.revision, record.band));

        if record.demand_hash != demand_hash {
            self.scratch_keys.clear();
            if let Some(band) = record.band {
                let unit = run.font_size / run.units_per_em as f32;
                for glyph in run.glyphs {
                    if let Some(bounds) = glyph_bounds(glyph.glyph_id)
                        && glyph_intersects_clip(run.style, glyph, bounds, unit, run.clip)
                    {
                        self.scratch_keys.push(GlyphKey {
                            font_key: run.font_key,
                            glyph_id: glyph.glyph_id,
                            resolution_band: band,
                        });
                    }
                }
                self.scratch_keys.sort_unstable();
                self.scratch_keys.dedup();
            }

            // Acquire first, so entries kept by the edit never look idle.
            atlas.acquire(&self.scratch_keys);
            atlas.release(&record.keys);
            std::mem::swap(&mut record.keys, &mut self.scratch_keys);
            record.demand_hash = demand_hash;
            record.resident = None;
        }

        let generation = atlas.residency_generation();
        if record.resident != Some(generation) {
            let mut complete = true;
            for key in &record.keys {
                if atlas.get(key).is_none() {
                    complete = false;
                    work.miss(atlas, *key);
                }
            }
            if complete {
                record.resident = Some(generation);
            }
        }
    }

    /// Release the demand and batches of runs this publication no longer shows.
    ///
    /// Surfaces this publication neither showed nor kept were destroyed or lost their
    /// text. A shown Surface releases the runs it no longer contains.
    pub fn end_publication<D: RenderDevice>(&mut self, atlas: &mut GlyphAtlas<D>) {
        let publication = self.publication;
        self.surfaces.retain(|_, surface| {
            if surface.seen != publication {
                for run in surface.runs.values() {
                    atlas.release(&run.keys);
                }
                return false;
            }

            if surface
                .shown
                .is_some_and(|shown| shown < surface.runs.len())
            {
                surface.runs.retain(|_, run| {
                    if run.seen == publication {
                        return true;
                    }

                    atlas.release(&run.keys);
                    false
                });
            }
            true
        });
    }

    /// Prepare one published run's retained batches for drawing.
    ///
    /// Batches rebuild after an edit or after a page they sample retires. Returns
    /// `false` when the run has no band or a demanded entry is not resident; the caller
    /// then draws analytic glyphs.
    pub fn prepare_text_run<D: RenderDevice>(
        &mut self,
        atlas: &GlyphAtlas<D>,
        run: &TextRun<'_>,
        stats: &mut RenderFrameWork,
    ) -> bool {
        let Some(record) = self
            .surfaces
            .get_mut(&run.entity)
            .and_then(|surface| surface.runs.get_mut(&run.style.identity))
        else {
            return false;
        };
        let Some(band) = record.band else {
            return false;
        };

        let generation = atlas.residency_generation();
        if record.resident != Some(generation) {
            if !record.keys.iter().all(|key| atlas.get(key).is_some()) {
                return false;
            }
            record.resident = Some(generation);
        }

        let reusable = record.built_hash == Some(record.geometry_hash)
            && record
                .batches
                .iter()
                .all(|batch| atlas.has_page(batch.page_index));
        if !reusable {
            rebuild_batches(atlas, record, run, band, &mut self.revision, stats);
        }

        true
    }

    /// Text runs of a Surface that draw analytically only until atlas population
    /// reaches them: each has a band and a demanded entry that is not resident, and
    /// none of its entries backs off after a failure. Runs without a band or with a
    /// backed-off entry stay analytic for other reasons and are not counted.
    pub fn unpopulated_runs<D: RenderDevice>(
        &self,
        entity: ipp_core::EntityId,
        atlas: &GlyphAtlas<D>,
    ) -> u32 {
        let Some(surface) = self.surfaces.get(&entity) else {
            return 0;
        };

        let generation = atlas.residency_generation();
        let waiting = surface.runs.values().filter(|run| {
            run.band.is_some()
                && run.resident != Some(generation)
                && run.keys.iter().any(|key| atlas.get(key).is_none())
                && !run.keys.iter().any(|key| atlas.population_deferred(key))
        });
        waiting.count() as u32
    }

    /// Retained batches of a prepared run as GUI storage pieces, in painter order.
    pub(crate) fn run_pieces(
        &self,
        entity: ipp_core::EntityId,
        identity: CanvasPrimitiveId,
    ) -> impl Iterator<Item = GuiPiece> + '_ {
        self.run(entity, identity)
            .into_iter()
            .flat_map(|run| run.batches.iter().enumerate())
            .map(move |(index, batch)| GuiPiece {
                key: GuiPieceKey::Glyphs(identity, index as u32),
                hash: batch.revision,
                len: batch.records.len(),
                page: Some(batch.page_index),
                bounds: batch.bounds,
                source: GuiPieceSource::Glyphs(identity, index as u32),
            })
    }

    /// Records of retained batch `index` of a run; empty when it does not exist.
    pub fn batch_records(
        &self,
        entity: ipp_core::EntityId,
        identity: CanvasPrimitiveId,
        index: u32,
    ) -> &[GuiGlyphRecord] {
        self.run(entity, identity)
            .and_then(|run| run.batches.get(index as usize))
            .map_or(&[], |batch| &batch.records)
    }

    fn run(
        &self,
        entity: ipp_core::EntityId,
        identity: CanvasPrimitiveId,
    ) -> Option<&RetainedGlyphRun> {
        self.surfaces.get(&entity)?.runs.get(&identity)
    }
}

/// A run before its first publication.
fn empty_run() -> RetainedGlyphRun {
    RetainedGlyphRun {
        band: None,
        demand_hash: None,
        geometry_hash: 0,
        hashed: None,
        keys: Vec::new(),
        resident: None,
        seen: 0,
        built_hash: None,
        batches: Vec::new(),
    }
}

// Keep short edits allocation-free without leaving a former long label's
// capacity on every retained run. A single batch is limited to 256 glyphs.
fn trim_spare<T>(values: &mut Vec<T>) {
    if values.capacity() > values.len().max(4).saturating_mul(4) {
        values.shrink_to_fit();
    }
}

fn glyph_bounds([x0, y0, x1, y1]: [f32; 4]) -> [f32; 4] {
    [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]
}

/// Replace a run's batches with complete geometry grouped by atlas page.
///
/// Quads join the last batch of their page unless a later batch holds an overlapping quad
/// of another colour. Same-colour coverage composites identically in either order, so a
/// run of one colour needs one batch per page however its pages interleave.
fn rebuild_batches<D: RenderDevice>(
    atlas: &GlyphAtlas<D>,
    record: &mut RetainedGlyphRun,
    run: &TextRun<'_>,
    band: u16,
    revision: &mut u64,
    stats: &mut RenderFrameWork,
) {
    let style = run.style;
    let unit = run.font_size / run.units_per_em as f32;
    let uniform = run
        .glyphs
        .iter()
        .all(|glyph| style.glyph_tint(glyph) == style.color);
    // Only the rebuilt prefix participates in page lookup and painter
    // ordering. The old suffix supplies reusable storage by batch index.
    let mut active = 0;

    for glyph in run.glyphs {
        let key = GlyphKey {
            font_key: run.font_key,
            glyph_id: glyph.glyph_id,
            resolution_band: band,
        };
        let Some(entry) = atlas.get(&key) else {
            continue;
        };

        let b = entry.font_bounds;
        if b[0] >= b[2] || b[1] >= b[3] {
            continue; // Omit empty/whitespace glyphs
        }

        let tint = style.glyph_tint(glyph);
        let color = [tint[0], tint[1], tint[2], tint[3] * style.opacity];
        if color[3] <= 0.0 {
            continue;
        }

        let origin_x = style.position[0] + glyph.position[0] * style.scale[0];
        let origin_y = style.position[1] + glyph.position[1] * style.scale[1];
        let x0 = origin_x + b[0] * unit * style.scale[0];
        let y0 = origin_y + b[1] * unit * style.scale[1];
        let x1 = origin_x + b[2] * unit * style.scale[0];
        let y1 = origin_y + b[3] * unit * style.scale[1];
        let rect = [x0, y0, x1, y1];
        let bounds = glyph_bounds(rect);
        let clip = run.clip;
        if bounds[2] <= clip[0]
            || bounds[0] >= clip[2]
            || bounds[3] <= clip[1]
            || bounds[1] >= clip[3]
        {
            continue;
        }

        let batches = &record.batches[..active];
        let target = batches
            .iter()
            .rposition(|batch| batch.page_index == entry.page_index)
            .filter(|&index| batches[index].records.len() < MAX_BATCH_GLYPHS)
            .filter(|&index| {
                uniform
                    || !batches[index + 1..]
                        .iter()
                        .flat_map(|batch| &batch.records)
                        .any(|quad| {
                            let other = glyph_bounds(quad.rect);
                            quad.color != color
                                && other[0] < bounds[2]
                                && bounds[0] < other[2]
                                && other[1] < bounds[3]
                                && bounds[1] < other[3]
                        })
            });

        let batch = if let Some(index) = target {
            &mut record.batches[index]
        } else {
            if active == record.batches.len() {
                record.batches.push(RetainedGlyphBatch::default());
            }
            let batch = &mut record.batches[active];
            active += 1;
            batch.records.clear();
            batch.bounds = None;
            batch.page_index = entry.page_index;
            *revision += 1;
            batch.revision = *revision;
            stats.statistics.gui_rebuilds += 1;
            batch
        };

        // Preserve the original corners for sampling mirrored glyphs.
        batch.records.push(GuiGlyphRecord {
            rect,
            uv: entry.uv,
            color,
            clip: run.clip,
        });
        let union = batch.bounds.get_or_insert(bounds);
        union[0] = union[0].min(bounds[0]);
        union[1] = union[1].min(bounds[1]);
        union[2] = union[2].max(bounds[2]);
        union[3] = union[3].max(bounds[3]);
    }

    // One texel of the band in logical units along each axis: about a projected pixel.
    let texel = [
        run.font_size * style.scale[0].abs() / f32::from(band),
        run.font_size * style.scale[1].abs() / f32::from(band),
    ];
    record.batches.truncate(active);
    trim_spare(&mut record.batches);
    for batch in &mut record.batches {
        trim_spare(&mut batch.records);
        batch.bounds = batch
            .bounds
            .and_then(|bounds| clipped_bounds(bounds, run.clip))
            .map(|bounds| {
                [
                    bounds[0] - texel[0],
                    bounds[1] - texel[1],
                    bounds[2] + texel[0],
                    bounds[3] + texel[1],
                ]
            });
    }

    record.built_hash = Some(record.geometry_hash);
}

#[cfg(test)]
#[path = "glyph_atlas_tests.rs"]
mod tests;
