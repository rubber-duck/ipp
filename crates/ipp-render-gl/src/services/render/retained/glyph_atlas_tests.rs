//! Tests for glyph coverage atlas packing, resolution bands with hysteresis, demand
//! accounting and page retirement, and retained text batch caching.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use super::super::records::{GuiGlyphRecord, GuiRecord, GuiRecordKind};
use super::super::shape_batches::GuiBatchRenderCache;
use super::super::surface_paint::SurfacePaint;
use super::{
    ATLAS_PAGE_SIZE, GlyphAtlas, GlyphAtlasLimits, GlyphBatchRenderCache, GlyphFrameWork, GlyphKey,
    GlyphPopulationBudget, MAX_POPULATES_PER_FRAME, POPULATE_RETRY_FRAMES, TextRun,
    select_resolution_band,
};
use crate::services::render::statistics::RenderFrameWork;
use crate::{RenderDevice, RenderError};
use ipp_core::services::asset_management::AssetKey;
use ipp_core::systems::canvas::{CanvasGlyph, CanvasPrimitiveId, CanvasPrimitiveStyle};
use ipp_render_scene::glyph_atlas::{
    ATLAS_DENSITY, ATLAS_MAX_DENSITY, BAND_HYSTERESIS, RESOLUTION_BANDS,
};

#[derive(Default)]
struct MockAtlasDevice {
    /// `(id, capacity)` of every GUI storage allocation.
    created_batches: Vec<(usize, usize)>,
    /// `(id, first, len)` of every GUI storage write.
    writes: Vec<(usize, usize, usize)>,
    deleted_batches: Vec<usize>,
    /// `(id, first, count)` of every GUI draw.
    draws: Vec<(usize, usize, usize)>,
    created_pages: Vec<u32>,
    deleted_pages: Vec<u32>,
    sampled_pages: Vec<u32>,
    next_id: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct MockBatch {
    id: usize,
}

impl RenderDevice for MockAtlasDevice {
    fn viewport_limits(&self) -> Option<crate::ViewportLimits> {
        None
    }

    type Program = u32;
    type Mesh = u32;
    type Texture = u32;
    type TextureReadback = ();
    type SurfacePath = u32;
    type SurfaceCacheTarget = ();
    type SurfaceInstances = ();
    type ShadowMap = u32;
    type GuiBatch = MockBatch;
    type GlyphAtlasPage = u32;

    fn set_lighting(
        &mut self,
        _program: &Self::Program,
        _model: &[f32; 16],
        _normal: &[f32; 16],
        _surface: &[f32; 3],
        _frame: &crate::RenderLightingFrame,
    ) -> Result<(), RenderError> {
        Ok(())
    }

    fn create_shadow_map(&mut self, _size: u32) -> Result<Self::ShadowMap, RenderError> {
        Ok(0)
    }

    fn begin_shadow(
        &mut self,
        _map: &Self::ShadowMap,
        _slot: u32,
        _grid: u32,
    ) -> Result<(), RenderError> {
        Ok(())
    }

    fn end_shadow(&mut self) -> Result<(), RenderError> {
        Ok(())
    }

    fn bind_shadow(
        &mut self,
        _program: &Self::Program,
        _map: &Self::ShadowMap,
        _frame: &crate::RenderLightingFrame,
    ) -> Result<(), RenderError> {
        Ok(())
    }

    fn delete_shadow_map(&mut self, _map: Self::ShadowMap) {}

    fn create_program(
        &mut self,
        _vertex: &str,
        _fragment: &str,
    ) -> Result<Self::Program, RenderError> {
        self.next_id += 1;
        Ok(self.next_id as u32)
    }

    fn create_mesh(&mut self, _asset: &ipp_core::MeshAsset) -> Result<Self::Mesh, RenderError> {
        self.next_id += 1;
        Ok(self.next_id as u32)
    }

    fn create_texture(
        &mut self,
        _width: u32,
        _height: u32,
        _pixels: &[u8],
    ) -> Result<Self::Texture, RenderError> {
        self.next_id += 1;
        Ok(self.next_id as u32)
    }

    fn allocate_texture(
        &mut self,
        _width: u32,
        _height: u32,
    ) -> Result<Self::Texture, RenderError> {
        self.next_id += 1;
        Ok(self.next_id as u32)
    }

    fn upload_texture_rows(
        &mut self,
        _texture: &Self::Texture,
        _width: u32,
        _first_row: u32,
        _rows: u32,
        _pixels: &[u8],
    ) -> Result<(), RenderError> {
        Ok(())
    }

    fn begin_frame(
        &mut self,
        _width: u32,
        _height: u32,
        _clear: &[f32; 4],
    ) -> Result<(), RenderError> {
        Ok(())
    }

    fn draw(
        &mut self,
        _program: &Self::Program,
        _mesh: &Self::Mesh,
        _mvp: &[f32; 16],
        _material: &[f32; 3],
        _pose: Option<(&Self::Mesh, f32)>,
        _texture: Option<&Self::Texture>,
    ) -> Result<(), RenderError> {
        Ok(())
    }

    fn end_frame(&mut self) -> Result<(), RenderError> {
        Ok(())
    }

    fn delete_mesh(&mut self, _mesh: Self::Mesh) {}

    fn delete_texture(&mut self, _texture: Self::Texture) {}

    fn delete_program(&mut self, _program: Self::Program) {}

    fn create_gui_batch(
        &mut self,
        _kind: GuiRecordKind,
        capacity: usize,
    ) -> Result<Self::GuiBatch, RenderError> {
        self.next_id += 1;
        let id = self.next_id;
        self.created_batches.push((id, capacity));
        Ok(MockBatch {
            id,
        })
    }

    fn write_gui_batch<R: GuiRecord>(
        &mut self,
        batch: &mut Self::GuiBatch,
        first: usize,
        records: &[R],
    ) -> Result<(), RenderError> {
        self.writes.push((batch.id, first, records.len()));
        Ok(())
    }

    fn delete_gui_batch(&mut self, batch: Self::GuiBatch) {
        self.deleted_batches.push(batch.id);
    }

    fn draw_gui_batch(
        &mut self,
        _program: &Self::Program,
        batch: &Self::GuiBatch,
        atlas: Option<&Self::Texture>,
        _mvp: &[f32; 16],
        first: usize,
        count: usize,
    ) -> Result<(), RenderError> {
        self.draws.push((batch.id, first, count));
        self.sampled_pages.extend(atlas);
        Ok(())
    }

    fn create_glyph_atlas_page(
        &mut self,
        _width: u32,
        _height: u32,
    ) -> Result<Self::GlyphAtlasPage, RenderError> {
        self.next_id += 1;
        let id = self.next_id as u32;
        self.created_pages.push(id);
        Ok(id)
    }

    fn delete_glyph_atlas_page(&mut self, page: Self::GlyphAtlasPage) {
        self.deleted_pages.push(page);
    }

    fn begin_glyph_atlas_page(&mut self, _page: &Self::GlyphAtlasPage) -> Result<(), RenderError> {
        Ok(())
    }

    fn end_glyph_atlas_page(&mut self) -> Result<(), RenderError> {
        Ok(())
    }

    fn glyph_atlas_texture(page: &Self::GlyphAtlasPage) -> &Self::Texture {
        page
    }
}

const FONT: AssetKey = AssetKey {
    slot: 1,
    generation: 1,
};

/// Font-unit bounds of every test glyph with coverage.
const INK: [f32; 4] = [0.0, -800.0, 600.0, 200.0];

/// Glyph without curves, such as a space: it needs no atlas entry.
const SPACE: u32 = 32;

/// Projected em height that selects band 32 without history.
const BAND_32_HEIGHT: f32 = 15.0;

/// Clip containing every test glyph.
const CLIP: [f32; 4] = [0.0, 0.0, 10.0, 10.0];

type Atlas = GlyphAtlas<MockAtlasDevice>;

fn key(glyph_id: u32, resolution_band: u16) -> GlyphKey {
    GlyphKey {
        font_key: FONT,
        glyph_id,
        resolution_band,
    }
}

fn style(item: u32) -> CanvasPrimitiveStyle {
    CanvasPrimitiveStyle {
        identity: CanvasPrimitiveId {
            target: ipp_core::systems::canvas::CanvasTarget {
                entity: ipp_core::EntityId::from_bits(u64::from(item)),
                component: ipp_core::ComponentValue::CANVAS_GLYPH_RUN,
                incarnation: 1,
            },
            part: ipp_core::systems::canvas::CanvasPart::Content,
        },
        position: [0.0; 2],
        scale: [1.0; 2],
        color: [1.0; 4],
        opacity: 1.0,
        clip: [
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::INFINITY,
            f32::INFINITY,
        ],
        layer: 0,
    }
}

fn glyphs(ids: &[u32]) -> Vec<CanvasGlyph> {
    ids.iter()
        .enumerate()
        .map(|(index, &glyph_id)| CanvasGlyph {
            glyph_id,
            position: [0.1 * index as f32, 0.1],
            color: None,
        })
        .collect()
}

fn text_run<'a>(
    entity: u64,
    style: &'a CanvasPrimitiveStyle,
    glyphs: &'a [CanvasGlyph],
) -> TextRun<'a> {
    TextRun {
        entity: ipp_core::EntityId::from_bits(entity),
        style,
        clip: CLIP,
        font_key: FONT,
        font_size: 0.05,
        units_per_em: 1000,
        glyphs,
    }
}

/// One World's retained text runs, their GUI storage and per-frame glyph work.
struct TestWorld {
    cache: GlyphBatchRenderCache,
    gui: GuiBatchRenderCache<MockAtlasDevice>,
    work: GlyphFrameWork,
}

impl TestWorld {
    fn new(device: &Rc<RefCell<MockAtlasDevice>>) -> Self {
        Self {
            cache: GlyphBatchRenderCache::default(),
            gui: GuiBatchRenderCache::new(device.clone()),
            work: GlyphFrameWork::default(),
        }
    }

    /// Publish in a Host frame of its own: `shown` runs are visible and `kept` Surfaces
    /// are culled.
    fn publish(&mut self, atlas: &mut Atlas, shown: &[(TextRun<'_>, f32)], kept: &[u64]) {
        atlas.begin_frame();
        self.publish_in_frame(atlas, shown, kept);
    }

    /// Establish reuse before testing allocation, drawing or eviction.
    fn publish_twice(&mut self, atlas: &mut Atlas, shown: &[(TextRun<'_>, f32)], kept: &[u64]) {
        self.publish(atlas, shown, kept);
        self.publish(atlas, shown, kept);
    }

    /// Publish within the current Host frame, beside other Worlds publishing in it.
    fn publish_in_frame(&mut self, atlas: &mut Atlas, shown: &[(TextRun<'_>, f32)], kept: &[u64]) {
        self.work.clear();
        atlas.begin_publication();
        self.cache.begin_publication();
        for &entity in kept {
            self.cache
                .keep_surface(ipp_core::EntityId::from_bits(entity));
        }

        for (run, height) in shown {
            self.cache.publish_run(
                atlas,
                run,
                SurfacePaint::UNKNOWN,
                *height,
                |glyph_id| (glyph_id != SPACE).then_some(INK),
                &mut self.work,
            );
        }

        self.cache.end_publication(atlas);
        atlas.release_if_unused();
    }

    /// Allocate every queued miss at `size` texels, as population does before drawing.
    fn populate(&mut self, atlas: &mut Atlas, size: u32) -> usize {
        self.populate_within(atlas, size, MAX_POPULATES_PER_FRAME)
    }

    fn populate_within(&mut self, atlas: &mut Atlas, size: u32, allowance: usize) -> usize {
        let queue = self.work.take_queue(allowance);
        for key in &queue {
            atlas.allocate_slot(&(), *key, size, size, INK).unwrap();
        }

        let populated = queue.len();
        self.work.restore_queue(queue);
        populated
    }

    /// Draw one run as the only GUI work of a Surface of its own, so each run keeps
    /// separate storage.
    fn draw(&mut self, atlas: &Atlas, run: &TextRun<'_>) -> (bool, RenderFrameWork) {
        let mut stats = RenderFrameWork::default();
        if !self.cache.prepare_text_run(atlas, run, &mut stats) {
            return (false, stats);
        }

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (run.entity, run.style.identity).hash(&mut hasher);
        self.gui
            .begin_surface(ipp_core::EntityId::from_bits(hasher.finish()));
        let identity = run.style.identity;
        self.gui
            .push_glyphs(self.cache.run_pieces(run.entity, identity));
        let cache = &self.cache;
        self.gui
            .commit_surface(
                |identity, batch| cache.batch_records(run.entity, identity, batch),
                &mut stats,
            )
            .unwrap();
        let pieces = self.gui.piece_count();
        self.gui
            .draw_pieces(
                &1,
                &2,
                0..pieces,
                [-1000.0, -1000.0, 1000.0, 1000.0],
                |page| atlas.page_texture(page),
                &[1.0; 16],
                &mut stats,
            )
            .unwrap();
        (true, stats)
    }

    /// Record counts of a run's retained batches.
    fn batch_lengths(&self, run: &TextRun<'_>) -> Vec<usize> {
        self.cache.surfaces[&run.entity].runs[&run.style.identity]
            .batches
            .iter()
            .map(|batch| batch.records.len())
            .collect()
    }
}

fn setup() -> (Rc<RefCell<MockAtlasDevice>>, Atlas, TestWorld) {
    let device = Rc::new(RefCell::new(MockAtlasDevice::default()));
    let atlas = GlyphAtlas::new(
        crate::services::render::retained::glyph_atlas::GlGlyphPages(device.clone()),
    );
    let world = TestWorld::new(&device);
    (device, atlas, world)
}

#[test]
fn text_uses_the_smallest_band_with_enough_texels_or_its_curves() {
    for (pixels, band) in [
        (4.0, 16),
        (8.0, 16),
        (8.1, 24),
        (12.0, 24),
        (13.0, 32),
        (16.0, 32),
        (17.0, 48),
        (24.0, 48),
        (25.0, 64),
        (32.0, 64),
    ] {
        assert_eq!(select_resolution_band(pixels, None), Some(band), "{pixels}");
    }

    // Too small for the samples of one pixel, or so large that every band is blurry.
    for pixels in [0.0, 3.9, 32.1, 80.0, f32::INFINITY, f32::NAN] {
        assert_eq!(select_resolution_band(pixels, None), None, "{pixels}");
    }
}

#[test]
fn band_hysteresis_keeps_the_current_band_only_while_text_shrinks() {
    // Band 32 is the smallest sharp one above 12 px, and stays until 10.8 px.
    for pixels in [16.0, 12.5, 11.9, 10.9, 12.1] {
        assert_eq!(
            select_resolution_band(pixels, Some(32)),
            Some(32),
            "{pixels}"
        );
    }
    assert_eq!(select_resolution_band(10.7, Some(32)), Some(24));

    // Text that grows past the density of its band looks blurry at once.
    assert_eq!(select_resolution_band(12.1, Some(24)), Some(32));
    assert_eq!(select_resolution_band(32.1, Some(64)), None);

    // The small end of the atlas has the same width.
    assert_eq!(select_resolution_band(3.7, Some(16)), Some(16));
    assert_eq!(select_resolution_band(3.5, Some(16)), None);
    assert_eq!(select_resolution_band(f32::NAN, Some(16)), None);
}

#[test]
fn stored_text_always_has_the_texels_that_its_pixels_need() {
    let bands = || RESOLUTION_BANDS.iter().map(|&band| Some(band));
    for tenth in 1..1000 {
        let pixels = tenth as f32 / 10.0;
        for current in bands().chain([None]) {
            if let Some(band) = select_resolution_band(pixels, current) {
                let density = f32::from(band) / pixels;
                assert!(density >= ATLAS_DENSITY, "{pixels} px, {current:?}");
                assert!(
                    density <= ATLAS_MAX_DENSITY / (1.0 - BAND_HYSTERESIS),
                    "{pixels} px, {current:?}"
                );
            }
        }
    }
}

#[test]
fn reuse_survives_page_retirement_but_expires_after_inactivity() {
    let (_, mut atlas, _) = setup();
    let glyph = key(8, 32);
    atlas.begin_frame();
    assert!(!atlas.reused(glyph));
    assert!(!atlas.reused(glyph));
    atlas.begin_frame();
    assert!(atlas.reused(glyph));
    let (_, page, _) = atlas.allocate_slot(&(), glyph, 24, 28, INK).unwrap();
    atlas.retire_page(page);
    assert!(atlas.get(&glyph).is_none());
    assert!(atlas.reused(glyph));
    for _ in 0..180 {
        atlas.begin_frame();
    }
    assert!(!atlas.reused(glyph));
}

#[test]
fn atlas_page_shelf_packing_allocates_slots_and_wraps_rows() {
    let (_, mut atlas, _) = setup();

    // Allocate first glyph: 30x20 pixels
    let (pos1, page1, entry1) = atlas
        .allocate_slot(&(), key(65, 24), 30, 20, [0.0, -100.0, 300.0, 100.0])
        .unwrap();

    assert_eq!(page1, 0);
    // 1-pixel border pad: slot_x is 0, content_x is 1
    assert_eq!(pos1, [1, 1]);
    assert_eq!(entry1.pixel_size, [30, 20]);
    assert_eq!(atlas.page_count(), 1);

    // Allocate second glyph in same row: 20x20
    let (pos2, page2, entry2) = atlas
        .allocate_slot(&(), key(66, 24), 20, 20, [0.0, -100.0, 200.0, 100.0])
        .unwrap();

    assert_eq!(page2, 0);
    // slot_w of previous was 30 + 2 = 32, so slot_x = 32, content_x = 33
    assert_eq!(pos2, [33, 1]);
    assert_eq!(entry2.pixel_size, [20, 20]);
}

#[test]
fn page_budget_rejects_demanded_pages_and_reclaims_idle_ones() {
    let (device, mut atlas, _) = setup();
    let max_pages = GlyphAtlasLimits::DEFAULT.max_pages;

    // Large glyphs fill one page each; every page holds a demanded entry.
    let demanded: Vec<_> = (0..max_pages as u32).map(|id| key(id, 64)).collect();
    atlas.acquire(&demanded);
    for (index, key) in demanded.iter().enumerate() {
        let (_, page, _) = atlas
            .allocate_slot(&(), *key, 500, 500, [0.0, 0.0, 1000.0, 1000.0])
            .unwrap();
        assert_eq!(page, index);
    }

    assert_eq!(atlas.page_count(), max_pages as u32);
    assert_eq!(
        atlas.resident_bytes(),
        max_pages * (ATLAS_PAGE_SIZE as usize * ATLAS_PAGE_SIZE as usize)
    );
    assert!(
        atlas
            .allocate_slot(&(), key(999, 64), 500, 500, [0.0; 4])
            .is_err(),
        "a full budget of demanded pages rejects the allocation"
    );

    // Once one page loses its demand, pressure reclaims it for the new entry.
    atlas.release(&demanded[1..2]);
    let (_, page, _) = atlas
        .allocate_slot(&(), key(999, 64), 500, 500, [0.0; 4])
        .unwrap();
    assert_eq!(page, max_pages);
    assert!(atlas.get(&demanded[1]).is_none());
    assert!(atlas.get(&demanded[0]).is_some());
    assert_eq!(atlas.take_retired_pages(), 1);

    // Clear releases all pages without counting retirements.
    atlas.clear();
    assert_eq!(atlas.page_count(), 0);
    assert_eq!(atlas.resident_bytes(), 0);
    assert_eq!(device.borrow().deleted_pages.len(), max_pages + 1);
    assert_eq!(atlas.take_retired_pages(), 0);
}

#[test]
fn coverage_evaluation_bounds_and_symmetry() {
    // Single vertical line segment: from (0, -10) to (0, 10)
    let curves = [[0.0, -10.0, 0.0, 0.0, 0.0, 10.0, 0.0, 0.0]];
    let pixels_per_unit = [1.0, 1.0];

    let cov_center = evaluate_glyph_coverage(&curves, [0.0, 0.0], pixels_per_unit);
    assert!((0.0..=1.0).contains(&cov_center));

    // Point far away should have near-zero coverage
    let cov_far = evaluate_glyph_coverage(&curves, [100.0, 100.0], pixels_per_unit);
    assert_eq!(cov_far, 0.0);
}

#[test]
fn warm_runs_reuse_demand_and_batches_without_rebuilding_keys() {
    let (device, mut atlas, mut world) = setup();
    let style = style(1);
    let glyphs = glyphs(&[10, 20, 10]);
    let run = text_run(42, &style, &glyphs);

    // Repeated letters count once in a frame.
    world.publish(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    assert_eq!(world.work.misses, 2);
    assert_eq!(world.populate(&mut atlas, 20), 0);
    assert!(!world.draw(&atlas, &run).0);
    world.publish(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    assert_eq!(world.work.misses, 2);
    assert_eq!(world.populate(&mut atlas, 20), 2);
    let (drawn, cold) = world.draw(&atlas, &run);
    assert!(drawn);
    assert_eq!(
        (cold.statistics.gui_rebuilds, cold.statistics.gui_batches),
        (1, 1)
    );
    assert_eq!(
        cold.statistics.uploaded_bytes,
        (3 * std::mem::size_of::<GuiGlyphRecord>()) as u32
    );

    let record = &world.cache.surfaces[&run.entity].runs[&style.identity];
    let keys = record.keys.as_ptr();
    let generation = atlas.residency_generation();

    // Warm: hashing finds the run unchanged; its key list and residency stay as they were.
    world.publish(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    assert_eq!(world.work.misses, 0);
    let record = &world.cache.surfaces[&run.entity].runs[&style.identity];
    assert_eq!(record.keys.as_ptr(), keys, "no demand set was rebuilt");
    assert_eq!(record.resident, Some(generation));
    let (drawn, warm) = world.draw(&atlas, &run);
    assert!(drawn);
    assert_eq!(
        (
            warm.statistics.gui_rebuilds,
            warm.statistics.gui_allocations
        ),
        (0, 0)
    );
    assert_eq!(warm.statistics.uploaded_bytes, 0);
    assert_eq!(warm.statistics.gui_batches, 1);
    assert_eq!(device.borrow().created_batches.len(), 1);
    assert_eq!(device.borrow().writes.len(), 1);
}

#[test]
fn text_edits_rebuild_the_run_and_update_its_demand() {
    let (device, mut atlas, mut world) = setup();
    let style = style(1);
    let before = glyphs(&[10]);
    let after = glyphs(&[10, 20]);

    world.publish_twice(
        &mut atlas,
        &[(text_run(42, &style, &before), BAND_32_HEIGHT)],
        &[],
    );
    world.populate(&mut atlas, 20);
    world.draw(&atlas, &text_run(42, &style, &before));

    // Appending a glyph misses until reuse, then rewrites the batch in its storage.
    let edited = text_run(42, &style, &after);
    world.publish_twice(&mut atlas, &[(edited, BAND_32_HEIGHT)], &[]);
    assert_eq!(world.work.misses, 1);
    assert!(
        !world.draw(&atlas, &edited).0,
        "a run waits for every demanded entry"
    );
    world.populate(&mut atlas, 20);
    let (drawn, stats) = world.draw(&atlas, &edited);
    assert!(drawn);
    assert_eq!(stats.statistics.gui_rebuilds, 1);
    assert_eq!(device.borrow().created_batches.len(), 1);
    assert_eq!(device.borrow().writes.len(), 2);
    assert_eq!(device.borrow().writes[1].2, 2);
    assert_eq!(atlas.demand_count(key(20, 32)), 1);
}

#[test]
fn edits_reuse_glyph_records_and_release_excess_capacity() {
    let (_, mut atlas, mut world) = setup();
    let style = style(1);
    let mut label = glyphs(&[1, 2, 1, 2, 1, 2, 1, 2]);
    let first = text_run(1, &style, &label);
    world.publish_twice(&mut atlas, &[(first, BAND_32_HEIGHT)], &[]);
    assert_eq!(world.populate(&mut atlas, 20), 2);
    assert!(world.draw(&atlas, &first).0);
    let batch = &world
        .cache
        .run(first.entity, style.identity)
        .unwrap()
        .batches[0];
    let allocation = batch.records.as_ptr();
    let revision = batch.revision;

    label.truncate(3);
    label[0].position[0] = 2.0;
    let shorter = text_run(1, &style, &label);
    world.publish(&mut atlas, &[(shorter, BAND_32_HEIGHT)], &[]);
    assert!(world.draw(&atlas, &shorter).0);
    let batch = &world
        .cache
        .run(shorter.entity, style.identity)
        .unwrap()
        .batches[0];
    assert_eq!(batch.records.as_ptr(), allocation);
    assert!(batch.revision > revision);
    assert_eq!(batch.records.len(), 3);
    assert!(batch.records[0].rect[0] > 1.0);

    label.resize(600, label[0]);
    let long = text_run(1, &style, &label);
    world.publish(&mut atlas, &[(long, BAND_32_HEIGHT)], &[]);
    assert!(world.draw(&atlas, &long).0);
    assert_eq!(world.batch_lengths(&long), [256, 256, 88]);

    let short = text_run(1, &style, &label[..1]);
    world.publish(&mut atlas, &[(short, BAND_32_HEIGHT)], &[]);
    assert!(world.draw(&atlas, &short).0);
    let batches = &world
        .cache
        .run(short.entity, style.identity)
        .unwrap()
        .batches;
    assert_eq!(batches.len(), 1);
    assert!(batches[0].records.capacity() <= 16);
    assert_eq!(batches[0].records.len(), 1);
}

#[test]
fn whitespace_glyphs_need_no_entries_and_emit_no_quads() {
    let (device, mut atlas, mut world) = setup();
    let style = style(1);
    // "A A": the space between two glyphs has no curves.
    let glyphs = glyphs(&[65, SPACE, 65]);
    let run = text_run(42, &style, &glyphs);

    world.publish_twice(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    assert_eq!(world.work.misses, 1);
    world.populate(&mut atlas, 20);

    // A resident entry with empty bounds is omitted from the quads too.
    atlas
        .allocate_slot(&(), key(SPACE, 32), 0, 0, [0.0; 4])
        .unwrap();
    assert!(world.draw(&atlas, &run).0);

    // Only 2 visible glyphs emitted quads.
    assert_eq!(device.borrow().writes[0].2, 2);
}

#[test]
fn runs_leaving_a_shown_surface_release_demand_and_batches() {
    let (_, mut atlas, mut world) = setup();
    let [first, second] = [style(1), style(2)];
    let glyphs_a = glyphs(&[1]);
    let glyphs_b = glyphs(&[2]);
    let run_a = text_run(42, &first, &glyphs_a);
    let run_b = text_run(42, &second, &glyphs_b);

    world.publish_twice(
        &mut atlas,
        &[(run_a, BAND_32_HEIGHT), (run_b, BAND_32_HEIGHT)],
        &[],
    );
    world.populate(&mut atlas, 20);
    world.draw(&atlas, &run_a);
    world.draw(&atlas, &run_b);
    let runs = |world: &TestWorld| {
        world
            .cache
            .surfaces
            .get(&run_a.entity)
            .map_or(0, |surface| surface.runs.len())
    };
    assert_eq!(runs(&world), 2);

    // The Surface stays visible without its second run.
    world.publish(&mut atlas, &[(run_a, BAND_32_HEIGHT)], &[]);
    assert_eq!(runs(&world), 1);
    assert_eq!(world.batch_lengths(&run_a), [1]);
    assert!(atlas.demand_count(key(2, 32)) == 0);
    assert!(
        atlas.get(&key(2, 32)).is_some(),
        "an entry without demand stays resident"
    );

    // A destroyed Surface releases the rest; with no demand left, the atlas empties.
    world.publish(&mut atlas, &[], &[]);
    assert_eq!(runs(&world), 0);
    assert_eq!(atlas.page_count(), 0);
    assert_eq!(atlas.take_retired_pages(), 1);
}

#[test]
fn committed_and_provisional_runs_of_one_node_keep_separate_batches() {
    use ipp_core::systems::canvas::CanvasPart;

    let (_, mut atlas, mut world) = setup();
    let gui_style = |part| CanvasPrimitiveStyle {
        identity: CanvasPrimitiveId {
            target: ipp_core::systems::canvas::CanvasTarget {
                entity: ipp_core::EntityId::from_bits(2),
                component: ipp_core::ComponentValue::CANVAS_BOX,
                incarnation: 1,
            },
            part,
        },
        ..style(0)
    };
    let label = gui_style(CanvasPart::Label);
    let composition = gui_style(CanvasPart::Composition);
    let committed = glyphs(&[3]);
    let provisional = glyphs(&[5, 5]);
    let label_run = text_run(42, &label, &committed);
    let composition_run = text_run(42, &composition, &provisional);

    // A composing text input publishes its committed and provisional runs
    // under one node; each keeps its own demand and batches.
    let composing = [
        (label_run, BAND_32_HEIGHT),
        (composition_run, BAND_32_HEIGHT),
    ];
    world.publish_twice(&mut atlas, &composing, &[]);
    assert_eq!(world.work.misses, 2);
    world.populate(&mut atlas, 20);
    assert!(world.draw(&atlas, &label_run).0);
    assert!(world.draw(&atlas, &composition_run).0);
    assert_eq!(world.batch_lengths(&label_run), [1]);
    assert_eq!(world.batch_lengths(&composition_run), [2]);

    // An unchanged composing frame rebuilds neither run.
    world.publish(&mut atlas, &composing, &[]);
    assert_eq!(world.work.misses, 0);
    for run in [&label_run, &composition_run] {
        let (drawn, warm) = world.draw(&atlas, run);
        assert!(drawn);
        assert_eq!(warm.statistics.gui_rebuilds, 0);
        assert_eq!(warm.statistics.uploaded_bytes, 0);
    }

    // Ending the composition releases only the provisional run.
    world.publish(&mut atlas, &[(label_run, BAND_32_HEIGHT)], &[]);
    let runs = &world.cache.surfaces[&label_run.entity].runs;
    assert_eq!(runs.len(), 1);
    assert!(runs.contains_key(&label.identity));
    assert!(atlas.demand_count(key(5, 32)) == 0);
    let (drawn, stats) = world.draw(&atlas, &label_run);
    assert!(drawn);
    assert_eq!(stats.statistics.gui_rebuilds, 0);
}

#[test]
fn culled_surfaces_keep_runs_bands_and_atlas_demand() {
    let (device, mut atlas, mut world) = setup();
    let style = style(1);
    let glyphs = glyphs(&[1]);
    let run = text_run(1, &style, &glyphs);

    world.publish_twice(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    world.populate(&mut atlas, 20);
    world.draw(&atlas, &run);
    let generation = atlas.residency_generation();

    // Culled for many frames: demand, entries and retained runs all survive.
    for _ in 0..4 {
        world.publish(&mut atlas, &[], &[1]);
    }
    assert_eq!(atlas.residency_generation(), generation);
    assert!(atlas.get(&key(1, 32)).is_some());
    assert!(device.borrow().deleted_pages.is_empty());
    assert!(device.borrow().deleted_batches.is_empty());

    world.publish(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    assert_eq!(world.work.misses, 0);
    let (drawn, visible_again) = world.draw(&atlas, &run);
    assert!(drawn);
    assert_eq!(visible_again.statistics.uploaded_bytes, 0);
    assert_eq!(visible_again.statistics.gui_rebuilds, 0);
    assert_eq!(visible_again.statistics.gui_allocations, 0);
    assert_eq!(device.borrow().created_batches.len(), 1);
}

#[test]
fn band_oscillation_neither_repopulates_nor_retires_pages() {
    let (device, mut atlas, mut world) = setup();
    let style = style(1);
    let glyphs = glyphs(&[1, 2, 3]);
    let run = text_run(1, &style, &glyphs);

    // 12.5 px selects band 32; camera jitter crosses the 12 px threshold repeatedly.
    world.publish_twice(&mut atlas, &[(run, 12.5)], &[]);
    world.populate(&mut atlas, 20);
    world.draw(&atlas, &run);
    let uploads = device.borrow().created_batches.len();
    for pixels in [11.9, 12.4, 11.1, 12.1, 10.9, 13.0] {
        world.publish(&mut atlas, &[(run, pixels)], &[]);
        assert_eq!(world.work.misses, 0, "{pixels}");
        let (drawn, stats) = world.draw(&atlas, &run);
        assert!(drawn);
        assert_eq!(
            (
                stats.statistics.uploaded_bytes,
                stats.statistics.gui_rebuilds
            ),
            (0, 0),
            "{pixels}"
        );
    }
    assert_eq!(device.borrow().created_batches.len(), uploads);
    assert_eq!(device.borrow().writes.len(), 1);

    // A real zoom changes bands once; returning finds the idle entries still resident.
    world.publish_twice(&mut atlas, &[(run, 20.0)], &[]);
    assert_eq!(world.work.misses, 3);
    world.populate(&mut atlas, 20);
    assert!(world.draw(&atlas, &run).0);
    world.publish(&mut atlas, &[(run, 14.0)], &[]);
    assert_eq!(
        world.work.misses, 0,
        "band 32 entries survived without demand"
    );
    assert!(world.draw(&atlas, &run).0);
    assert_eq!(atlas.take_retired_pages(), 0);
    assert!(device.borrow().deleted_pages.is_empty());
}

#[test]
fn idle_pages_persist_until_the_configured_frame_limit() {
    let (_, mut atlas, mut world) = setup();
    atlas.set_limits(GlyphAtlasLimits {
        max_pages: 4,
        idle_page_frames: 3,
    });
    let [kept, dropped] = [style(1), style(2)];
    let glyphs_kept = glyphs(&[1]);
    let glyphs_dropped = glyphs(&[2]);
    let kept_run = text_run(1, &kept, &glyphs_kept);
    let dropped_run = text_run(1, &dropped, &glyphs_dropped);

    // Each run's glyph lands on its own page.
    world.publish_twice(&mut atlas, &[(kept_run, BAND_32_HEIGHT)], &[]);
    world.populate(&mut atlas, 500);
    world.publish_twice(
        &mut atlas,
        &[(kept_run, BAND_32_HEIGHT), (dropped_run, BAND_32_HEIGHT)],
        &[],
    );
    world.populate(&mut atlas, 500);
    assert_eq!(atlas.page_count(), 2);

    // The dropped run's page stays for the configured number of idle frames.
    world.publish(&mut atlas, &[(kept_run, BAND_32_HEIGHT)], &[]);
    for _ in 0..2 {
        world.publish(&mut atlas, &[(kept_run, BAND_32_HEIGHT)], &[]);
        assert_eq!(atlas.page_count(), 2);
    }
    world.publish(&mut atlas, &[(kept_run, BAND_32_HEIGHT)], &[]);
    assert_eq!(atlas.page_count(), 1);
    assert_eq!(atlas.take_retired_pages(), 1);
    assert!(atlas.get(&key(1, 32)).is_some());
}

/// Begin one Host frame in which every World publishes `shown`.
fn publish_frame(atlas: &mut Atlas, worlds: &mut [TestWorld], shown: &[(TextRun<'_>, f32)]) {
    atlas.begin_frame();
    for world in worlds {
        world.publish_in_frame(atlas, shown, &[]);
    }
}

/// Host frames after a page loses its last demand until it retires, while `panels`
/// Worlds publish glyph demand in every frame.
fn idle_retirement_frames(panels: usize) -> u64 {
    let (device, mut atlas, _) = setup();
    let mut worlds: Vec<TestWorld> = (0..panels).map(|_| TestWorld::new(&device)).collect();
    let [kept, dropped] = [style(1), style(2)];
    let glyphs_kept = glyphs(&[1]);
    let glyphs_dropped = glyphs(&[2]);
    let kept_run = [(text_run(1, &kept, &glyphs_kept), BAND_32_HEIGHT)];
    let both = [
        kept_run[0],
        (text_run(1, &dropped, &glyphs_dropped), BAND_32_HEIGHT),
    ];
    let mut frame = |atlas: &mut Atlas, shown: &[(TextRun<'_>, f32)]| {
        publish_frame(atlas, &mut worlds, shown);
        worlds[0].populate(atlas, 500);
    };

    // Each run's glyph lands on its own page; then every panel drops one of them.
    frame(&mut atlas, &kept_run);
    frame(&mut atlas, &both);
    frame(&mut atlas, &both);
    assert_eq!(atlas.page_count(), 2);
    frame(&mut atlas, &kept_run);
    for frames in 1..=1000 {
        frame(&mut atlas, &kept_run);
        if atlas.page_count() == 1 {
            assert!(atlas.get(&key(1, 32)).is_some());
            return frames;
        }
    }
    panic!("idle page never retired");
}

/// Host frames a glyph whose population just failed waits before it is queued again,
/// while `panels` Worlds publish its demand in every frame.
fn population_retry_frames(panels: usize) -> u64 {
    let (device, mut atlas, _) = setup();
    let mut worlds: Vec<TestWorld> = (0..panels).map(|_| TestWorld::new(&device)).collect();
    let style = style(1);
    let glyphs = glyphs(&[1, 2]);
    let shown = [(text_run(1, &style, &glyphs), BAND_32_HEIGHT)];
    publish_frame(&mut atlas, &mut worlds, &shown);
    atlas.allocate_slot(&(), key(1, 32), 20, 20, INK).unwrap();
    atlas.allocate_slot(&(), key(2, 32), 20, 20, INK).unwrap();
    atlas.abandon_population(key(2, 32));
    for frames in 1..=64 {
        publish_frame(&mut atlas, &mut worlds, &shown);
        let queue = worlds[0].work.take_queue(MAX_POPULATES_PER_FRAME);
        if queue == [key(2, 32)] {
            return frames;
        }
    }
    panic!("backed-off glyph never retried");
}

#[test]
fn many_presented_canvases_age_the_atlas_once_per_host_frame() {
    // Sixteen panels publishing in one Host frame advance the clocks once, not sixteen
    // times: idle pages and failed glyphs wait the same frames as with one panel.
    let idle = GlyphAtlasLimits::DEFAULT.idle_page_frames;
    assert_eq!(idle_retirement_frames(1), idle);
    assert_eq!(idle_retirement_frames(16), idle);
    assert_eq!(population_retry_frames(1), POPULATE_RETRY_FRAMES);
    assert_eq!(population_retry_frames(16), POPULATE_RETRY_FRAMES);
}

#[test]
fn retiring_one_page_rebuilds_only_the_runs_that_sample_it() {
    let (device, mut atlas, mut world) = setup();
    atlas.set_limits(GlyphAtlasLimits {
        max_pages: 2,
        idle_page_frames: 600,
    });
    let [first, second, third] = [style(1), style(2), style(3)];
    let [glyphs_a, glyphs_b, glyphs_c] = [glyphs(&[1]), glyphs(&[2]), glyphs(&[3])];
    let run_a = text_run(1, &first, &glyphs_a);
    let run_b = text_run(1, &second, &glyphs_b);
    let run_c = text_run(1, &third, &glyphs_c);

    world.publish_twice(&mut atlas, &[(run_a, BAND_32_HEIGHT)], &[]);
    world.populate(&mut atlas, 500);
    world.publish_twice(
        &mut atlas,
        &[(run_a, BAND_32_HEIGHT), (run_b, BAND_32_HEIGHT)],
        &[],
    );
    world.populate(&mut atlas, 500);
    world.draw(&atlas, &run_a);
    world.draw(&atlas, &run_b);
    assert_eq!(atlas.page_count(), 2);

    // Run A leaves; a new run needs a page, so pressure reclaims A's idle page.
    world.publish_twice(
        &mut atlas,
        &[(run_b, BAND_32_HEIGHT), (run_c, BAND_32_HEIGHT)],
        &[],
    );
    world.populate(&mut atlas, 500);
    assert_eq!(atlas.take_retired_pages(), 1);
    let (_, b_stats) = world.draw(&atlas, &run_b);
    assert_eq!(
        (
            b_stats.statistics.gui_rebuilds,
            b_stats.statistics.uploaded_bytes
        ),
        (0, 0)
    );

    // Run A returns: its entry misses, repopulates and only A rebuilds.
    world.publish(
        &mut atlas,
        &[
            (run_a, BAND_32_HEIGHT),
            (run_b, BAND_32_HEIGHT),
            (run_c, BAND_32_HEIGHT),
        ],
        &[],
    );
    assert_eq!(world.work.misses, 1);
    assert!(!world.draw(&atlas, &run_a).0);
    let (_, b_stats) = world.draw(&atlas, &run_b);
    assert_eq!(
        (
            b_stats.statistics.gui_rebuilds,
            b_stats.statistics.uploaded_bytes
        ),
        (0, 0)
    );
    assert_eq!(device.borrow().deleted_pages.len(), 1);
}

#[test]
fn a_retired_page_rebuilds_its_runs_after_repopulation_and_only_then() {
    let (device, mut atlas, mut world) = setup();
    let [first, second] = [style(1), style(2)];
    let [glyphs_a, glyphs_b] = [glyphs(&[1]), glyphs(&[2])];
    let run_a = text_run(1, &first, &glyphs_a);
    let run_b = text_run(1, &second, &glyphs_b);
    let shown = [(run_a, BAND_32_HEIGHT), (run_b, BAND_32_HEIGHT)];

    world.publish_twice(&mut atlas, &shown[..1], &[]);
    world.populate(&mut atlas, 500);
    world.publish_twice(&mut atlas, &shown, &[]);
    world.populate(&mut atlas, 500);
    world.draw(&atlas, &run_a);
    world.draw(&atlas, &run_b);
    let page_a = atlas.get(&key(1, 32)).unwrap().page_index;

    // Retire A's page directly, as a pressure reclaim of a partially live page would.
    atlas.retire_page(page_a);
    world.publish_twice(&mut atlas, &shown, &[]);
    assert_eq!(world.work.misses, 1);
    world.populate(&mut atlas, 500);
    let (drawn, a_stats) = world.draw(&atlas, &run_a);
    assert!(drawn);
    assert_eq!(
        a_stats.statistics.gui_rebuilds, 1,
        "A samples the retired page"
    );
    let (_, b_stats) = world.draw(&atlas, &run_b);
    assert_eq!(
        b_stats.statistics.gui_rebuilds, 0,
        "B samples only a live page"
    );

    // The rebuilt run is warm again.
    world.publish(&mut atlas, &shown, &[]);
    let (_, a_stats) = world.draw(&atlas, &run_a);
    assert_eq!(
        (
            a_stats.statistics.gui_rebuilds,
            a_stats.statistics.uploaded_bytes
        ),
        (0, 0)
    );
    // Cold writes of A and B, then A's single rebuild.
    assert_eq!(device.borrow().writes.len(), 3);
}

#[test]
fn pressure_reclaims_a_partially_live_page_when_no_page_is_idle() {
    let (_, mut atlas, mut world) = setup();
    let style = style(1);
    let all = glyphs(&[0, 1, 2, 3, 4, 5, 6, 7]);
    let live = glyphs(&[0, 2, 4, 6]);

    // Two entries per page; afterwards only one entry on every page stays demanded.
    world.publish_twice(
        &mut atlas,
        &[(text_run(1, &style, &all), BAND_32_HEIGHT)],
        &[],
    );
    let queue = world.work.take_queue(MAX_POPULATES_PER_FRAME);
    for key in &queue {
        atlas.allocate_slot(&(), *key, 500, 240, INK).unwrap();
    }
    world.work.restore_queue(queue);
    world.publish(
        &mut atlas,
        &[(text_run(1, &style, &live), BAND_32_HEIGHT)],
        &[],
    );
    assert_eq!(atlas.page_count(), 4);
    let generation = atlas.residency_generation();

    assert!(atlas.allocate_slot(&(), key(9, 32), 500, 240, INK).is_err());
    assert_eq!(
        atlas.page_count(),
        4,
        "no page is idle, so allocation fails"
    );

    // The next publication reclaims the page holding the most stale entries.
    world.publish(
        &mut atlas,
        &[(text_run(1, &style, &live), BAND_32_HEIGHT)],
        &[],
    );
    assert_eq!(atlas.page_count(), 3);
    assert_ne!(atlas.residency_generation(), generation);
    assert!(atlas.get(&key(0, 32)).is_none());
    assert!(atlas.get(&key(2, 32)).is_some());
    assert_eq!(
        world.work.misses, 1,
        "the live entry of the reclaimed page misses"
    );
    atlas.allocate_slot(&(), key(9, 32), 500, 240, INK).unwrap();
    assert_eq!(atlas.page_count(), 4);
}

#[test]
fn lowered_page_budget_retires_pages_at_the_next_publication() {
    let (_, mut atlas, mut world) = setup();
    let style = style(1);
    let glyphs = glyphs(&[1, 2, 3]);
    let run = text_run(1, &style, &glyphs);

    world.publish_twice(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    world.populate(&mut atlas, 500);
    assert_eq!(atlas.page_count(), 3);

    atlas.set_limits(GlyphAtlasLimits {
        max_pages: 1,
        idle_page_frames: 600,
    });
    world.publish(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    assert_eq!(atlas.page_count(), 1);
    assert_eq!(atlas.take_retired_pages(), 2);
    assert_eq!(world.work.misses, 2);
    assert!(
        !world.draw(&atlas, &run).0,
        "text stays analytic while entries miss"
    );
}

#[test]
fn demand_is_shared_across_worlds_until_the_last_world_releases_it() {
    let (device, mut atlas, mut first) = setup();
    let mut second = TestWorld::new(&device);
    let style = style(1);
    let glyphs = glyphs(&[1]);
    let run = text_run(1, &style, &glyphs);

    first.publish_twice(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    first.populate(&mut atlas, 20);
    second.publish(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    assert_eq!(second.work.misses, 0, "Worlds share font coverage");
    assert_eq!(atlas.demand_count(key(1, 32)), 2);

    first.cache.release_demand(&mut atlas);
    atlas.release_if_unused();
    assert_eq!(atlas.page_count(), 1);
    assert!(second.draw(&atlas, &run).0);

    second.cache.release_demand(&mut atlas);
    atlas.release_if_unused();
    assert_eq!(atlas.resident_bytes(), 0);
    assert!(second.cache.surfaces.is_empty());
}

#[test]
fn page_interleaved_runs_draw_once_per_page() {
    let (device, mut atlas, mut world) = setup();
    let style = style(1);
    // Overlapping glyphs of one colour alternate between two pages.
    let mut glyphs = glyphs(&[1, 2, 1, 2, 1]);
    for glyph in &mut glyphs {
        glyph.position = [0.1, 0.1];
    }
    let run = text_run(1, &style, &glyphs);

    world.publish_twice(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    world.populate(&mut atlas, 500);
    let pages = device.borrow().created_pages.clone();
    let (drawn, cold) = world.draw(&atlas, &run);
    assert!(drawn);
    assert_eq!(cold.statistics.gui_batches, 2, "{cold:?}");
    assert_eq!(device.borrow().sampled_pages, [pages[0], pages[1]]);

    let (_, warm) = world.draw(&atlas, &run);
    assert_eq!(
        (warm.statistics.uploaded_bytes, warm.statistics.gui_batches),
        (0, 2)
    );
    drop(world);
    assert_eq!(
        device.borrow().deleted_batches.len(),
        1,
        "the run's storage"
    );
    drop(atlas);
    assert_eq!(device.borrow().deleted_pages.len(), 2);
}

#[test]
fn overlapping_glyphs_of_different_colours_keep_painter_order_across_pages() {
    let (device, mut atlas, mut world) = setup();
    let style = style(1);
    let mut glyphs = glyphs(&[1, 2, 1, 2]);
    for (index, glyph) in glyphs.iter_mut().enumerate() {
        glyph.color = Some([index as f32 * 0.25, 0.0, 0.0, 1.0]);
    }
    // The last glyph sits apart and may join its page's earlier batch.
    for glyph in &mut glyphs[..3] {
        glyph.position = [0.1, 0.1];
    }
    glyphs[3].position = [5.0, 0.1];
    let run = text_run(1, &style, &glyphs);

    world.publish_twice(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    world.populate(&mut atlas, 500);
    let pages = device.borrow().created_pages.clone();
    world.draw(&atlas, &run);
    assert_eq!(
        device.borrow().sampled_pages,
        [pages[0], pages[1], pages[0]],
        "the third glyph paints over the second"
    );
    assert_eq!(world.batch_lengths(&run), [1, 2, 1]);

    // Rebuild using the same slots with reversed page order and mirrored
    // corners. The overlap barrier still applies in screen coordinates.
    for glyph in &mut glyphs {
        glyph.glyph_id = 3 - glyph.glyph_id;
    }
    let mirrored = CanvasPrimitiveStyle {
        position: [6., 0.],
        scale: [-1., 1.],
        ..style
    };
    let run = text_run(1, &mirrored, &glyphs);
    world.publish(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    assert!(world.draw(&atlas, &run).0);
    assert_eq!(world.batch_lengths(&run), [1, 2, 1]);
    assert_eq!(
        &device.borrow().sampled_pages[3..],
        &[pages[1], pages[0], pages[1]]
    );
    let first = world.cache.batch_records(run.entity, mirrored.identity, 0)[0];
    assert!(first.rect[0] > first.rect[2]);
}

#[test]
fn clipped_glyphs_never_generate_records_and_long_runs_split_bounded_batches() {
    let (device, mut atlas, mut world) = setup();
    let style = style(1);
    let mut glyphs = vec![
        CanvasGlyph {
            glyph_id: 1,
            position: [0.1; 2],
            color: None,
        };
        600
    ];
    glyphs.extend(vec![
        CanvasGlyph {
            glyph_id: 1,
            position: [20.0; 2],
            color: None,
        };
        600
    ]);
    let run = text_run(1, &style, &glyphs);

    world.publish_twice(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    world.populate(&mut atlas, 20);
    let (_, stats) = world.draw(&atlas, &run);
    assert_eq!(stats.statistics.gui_batches, 3);
    assert_eq!(stats.summary.triangles, 1200);
    assert!(
        device
            .borrow()
            .writes
            .iter()
            .all(|&(_, _, records)| records <= 256)
    );
    assert_eq!(world.batch_lengths(&run).iter().sum::<usize>(), 600);
}

#[test]
fn unchanged_paint_revisions_skip_run_hashing_until_revision_or_band_change() {
    let (_, mut atlas, mut world) = setup();
    let style = style(1);
    let first = glyphs(&[1, 2]);
    let edited = glyphs(&[1, 3]);
    let publish = |world: &mut TestWorld,
                   atlas: &mut Atlas,
                   glyphs: &[CanvasGlyph],
                   paint: SurfacePaint,
                   height: f32| {
        world.work.clear();
        atlas.begin_frame();
        atlas.begin_publication();
        world.cache.begin_publication();
        world.cache.publish_run(
            atlas,
            &text_run(1, &style, glyphs),
            paint,
            height,
            |glyph_id| (glyph_id != SPACE).then_some(INK),
            &mut world.work,
        );
        world.cache.end_publication(atlas);
        world.work.misses
    };
    let paint = |revision, reusable| SurfacePaint {
        opacity: 1.0,
        revision,
        reusable,
        patched: 0,
        kept: 0,
    };

    assert_eq!(
        publish(
            &mut world,
            &mut atlas,
            &first,
            paint(4, false),
            BAND_32_HEIGHT
        ),
        2
    );

    // Reused hashes keep the published demand: the new glyph 3 is not demanded.
    publish(
        &mut world,
        &mut atlas,
        &edited,
        paint(4, true),
        BAND_32_HEIGHT,
    );
    assert!(atlas.get(&key(3, 32)).is_none());
    assert!(!world.work.missing.contains(&key(3, 32)));

    // A new revision hashes the run again and demands the new glyph.
    publish(
        &mut world,
        &mut atlas,
        &edited,
        paint(5, false),
        BAND_32_HEIGHT,
    );
    assert!(world.work.missing.contains(&key(3, 32)));

    // A band change hashes again even under a reusable revision.
    publish(&mut world, &mut atlas, &edited, paint(5, true), 30.0);
    assert!(world.work.missing.contains(&key(3, 64)));
}

#[test]
fn population_queue_is_bounded_per_frame_and_resumes_next_frame() {
    let (_, mut atlas, mut world) = setup();
    let style = style(1);
    let ids: Vec<u32> = (100..100 + MAX_POPULATES_PER_FRAME as u32 + 8).collect();
    // Rows of 64 keep every glyph inside the clip.
    let glyphs: Vec<CanvasGlyph> = ids
        .iter()
        .enumerate()
        .map(|(index, &glyph_id)| CanvasGlyph {
            glyph_id,
            position: [0.1 * (index % 64) as f32, 0.1 + 0.5 * (index / 64) as f32],
            color: None,
        })
        .collect();
    let run = text_run(1, &style, &glyphs);

    world.publish_twice(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    assert_eq!(world.work.misses, ids.len() as u32);
    assert_eq!(world.populate(&mut atlas, 4), MAX_POPULATES_PER_FRAME);
    assert_eq!(world.cache.unpopulated_runs(run.entity, &atlas), 1);
    assert!(!world.draw(&atlas, &run).0);

    world.publish(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    assert_eq!(world.work.misses, 8);
    assert_eq!(world.populate(&mut atlas, 4), 8);
    assert_eq!(world.cache.unpopulated_runs(run.entity, &atlas), 0);
    assert!(world.draw(&atlas, &run).0);
}

#[test]
fn population_allowance_defers_the_rest_of_the_queue() {
    let (_, mut atlas, mut world) = setup();
    let style = style(1);
    let glyphs = glyphs(&[100, 101, 102, 103, 104]);
    let run = text_run(1, &style, &glyphs);

    world.publish_twice(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    assert_eq!(world.populate_within(&mut atlas, 4, 3), 3);
    assert_eq!(world.cache.unpopulated_runs(run.entity, &atlas), 1);
    assert!(!world.draw(&atlas, &run).0);

    world.publish(&mut atlas, &[(run, BAND_32_HEIGHT)], &[]);
    assert_eq!(world.work.misses, 2, "deferred entries miss again");
    assert_eq!(world.populate_within(&mut atlas, 4, 3), 2);
    assert!(world.draw(&atlas, &run).0);
}

#[test]
fn webgl_population_shares_raster_cost_across_outputs() {
    let mut budget = GlyphPopulationBudget::default();
    let mut work = GlyphFrameWork::default();
    work.queue.extend((0..40).map(|id| key(id, 32)));
    assert_eq!(budget.take_webgl_queue(&mut work).len(), 40);
    work.populates = 40;

    work.queue.extend((40..240).map(|id| key(id, 64)));
    assert_eq!(budget.take_webgl_queue(&mut work).len(), 80);

    work.clear();
    work.queue.extend((0..240).map(|id| key(id, 16)));
    assert_eq!(budget.take_webgl_queue(&mut work).len(), 200);

    work.clear();
    budget.set_budget_ms(0.05);
    work.queue.extend((0..20).map(|id| key(id, 64)));
    assert_eq!(budget.take_webgl_queue(&mut work).len(), 2);
    work.populates = 2;
    work.queue.push(key(20, 32));
    assert_eq!(budget.take_webgl_queue(&mut work).len(), 1);

    work.clear();
    budget.set_budget_ms(f64::MIN_POSITIVE);
    work.queue.extend((0..20).map(|id| key(id, 64)));
    assert_eq!(budget.take_webgl_queue(&mut work).len(), 1);
    work.failures = 1;
    work.queue.push(key(20, 16));
    assert!(budget.take_webgl_queue(&mut work).is_empty());

    work.clear();
    budget.set_budget_ms(0.0);
    work.queue.push(key(0, 16));
    assert!(budget.take_webgl_queue(&mut work).is_empty());

    budget.set_budget_ms(f64::INFINITY);
    work.queue.extend((0..600).map(|id| key(id, 64)));
    assert_eq!(
        budget.take_webgl_queue(&mut work).len(),
        MAX_POPULATES_PER_FRAME
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_population_budget_adapts_to_slow_and_fast_passes() {
    let mut budget = GlyphPopulationBudget::default();

    // Measured passes set the per-glyph cost: 0.01 ms per glyph fills 2 ms with 200.
    for _ in 0..32 {
        budget.record(100, 1.0);
    }
    assert_eq!(budget.allowance(), 200);

    // A slow pass still allows progress. A fast one-glyph pass can recover the estimate.
    for _ in 0..32 {
        let count = budget.allowance().min(10);
        budget.record(count, 3.0 * count as f64);
    }
    assert_eq!(budget.allowance(), 1);
    budget.record(1, 0.001);
    budget.record(1, 0.001);
    assert!(budget.allowance() > 1);
    for _ in 0..64 {
        budget.record(1000, 0.001);
    }
    assert_eq!(budget.allowance(), MAX_POPULATES_PER_FRAME);

    // Tiny passes are dominated by fixed costs and leave the estimate alone.
    budget.record(2, 100.0);
    assert_eq!(budget.allowance(), MAX_POPULATES_PER_FRAME);

    budget.set_budget_ms(f64::MIN_POSITIVE);
    assert_eq!(budget.allowance(), 1);
    budget.set_budget_ms(0.0);
    assert_eq!(budget.allowance(), 0);
    budget.set_budget_ms(f64::INFINITY);
    assert_eq!(budget.allowance(), MAX_POPULATES_PER_FRAME);
}

#[test]
fn failed_population_backs_off_without_invalidating_retained_runs() {
    let (_, mut atlas, mut world) = setup();
    let style = style(1);
    let glyphs = glyphs(&[1, 2]);
    let run = text_run(1, &style, &glyphs);
    let shown = [(run, BAND_32_HEIGHT)];

    world.publish(&mut atlas, &shown, &[]);
    atlas.allocate_slot(&(), key(1, 32), 20, 20, INK).unwrap();
    let generation = atlas.residency_generation();

    atlas.allocate_slot(&(), key(2, 32), 20, 20, INK).unwrap();
    atlas.abandon_population(key(2, 32));
    assert!(atlas.get(&key(2, 32)).is_none());
    assert!(atlas.get(&key(1, 32)).is_some());
    assert_eq!(
        atlas.residency_generation(),
        generation,
        "populated runs keep their UVs"
    );

    // Frames until the glyph is queued for population again.
    let deferred_frames = |atlas: &mut Atlas, world: &mut TestWorld| {
        for frames in 1..=64 {
            world.publish(atlas, &shown, &[]);
            let queue = world.work.take_queue(MAX_POPULATES_PER_FRAME);
            let queued = queue == [key(2, 32)];
            world.work.restore_queue(queue);
            if queued {
                return frames;
            }

            assert!(atlas.population_deferred(&key(2, 32)));
        }
        panic!("backed-off glyph never retried");
    };
    assert_eq!(
        deferred_frames(&mut atlas, &mut world),
        POPULATE_RETRY_FRAMES
    );

    // A repeated failure doubles the wait instead of retrying every frame.
    atlas.abandon_population(key(2, 32));
    assert_eq!(
        deferred_frames(&mut atlas, &mut world),
        2 * POPULATE_RETRY_FRAMES
    );

    // Losing demand clears the back-off state.
    atlas.abandon_population(key(2, 32));
    let single = glyphs[..1].to_vec();
    world.publish(
        &mut atlas,
        &[(text_run(1, &style, &single), BAND_32_HEIGHT)],
        &[],
    );
    assert!(!atlas.population_deferred(&key(2, 32)));
    assert_eq!(atlas.residency_generation(), generation);
}

#[test]
fn context_loss_keeps_slots_and_bands_for_identical_recovered_coverage() {
    let (device, mut atlas, mut world) = setup();
    let [earlier, text] = [style(1), style(2)];
    let [glyphs_earlier, glyphs_text] = [glyphs(&[9]), glyphs(&[1])];
    let earlier_run = text_run(1, &earlier, &glyphs_earlier);
    let run = text_run(1, &text, &glyphs_text);

    // History: an entry that later loses demand occupies the first slot, and camera
    // motion keeps band 24 through hysteresis where a fresh run would select band 16.
    world.publish_twice(&mut atlas, &[(earlier_run, 11.0)], &[]);
    world.populate(&mut atlas, 20);
    world.publish_twice(&mut atlas, &[(run, 11.0)], &[]);
    world.populate(&mut atlas, 20);
    world.publish(&mut atlas, &[(run, 7.5)], &[]);
    assert!(world.draw(&atlas, &run).0);
    let before = *atlas.get(&key(1, 24)).unwrap();
    let deleted_batches = device.borrow().deleted_batches.len();

    // Context loss releases GUI storage and keeps the runs' bands and demand.
    world.gui.clear();
    world.cache.release_context();
    atlas.release_context();
    assert_eq!(atlas.page_count(), 0);
    assert!(atlas.get(&key(1, 24)).is_none());
    assert_eq!(device.borrow().deleted_pages.len(), 1);
    assert_eq!(device.borrow().deleted_batches.len(), deleted_batches + 1);

    // Recovery repopulates the demanded entry into its original slot at the same band.
    world.publish(&mut atlas, &[(run, 7.5)], &[]);
    assert_eq!(world.work.misses, 1);
    assert_eq!(world.populate(&mut atlas, 20), 1);
    assert_eq!(*atlas.get(&key(1, 24)).unwrap(), before);
    assert!(
        atlas.get(&key(9, 24)).is_none(),
        "entries without demand stay empty"
    );
    assert_eq!(device.borrow().created_pages.len(), 2);
    let (drawn, recovered) = world.draw(&atlas, &run);
    assert!(drawn);
    assert_eq!(recovered.statistics.gui_rebuilds, 1);
}

#[test]
fn the_projected_em_accounts_for_perspective_rotation_and_grazing_angles() {
    use super::projected_em;
    let screen = (800, 600);
    let mut m = [0.0; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[15] = 4.0;
    // On a screen that is wider than high, this transform widens the em as well.
    assert_eq!(projected_em(&m, [0.0; 2], [0.2; 2], screen), 20.0);
    assert_eq!(projected_em(&m, [0.0; 2], [0.1, 0.2], screen), 15.0);
    m[15] = 2.0;
    assert_eq!(projected_em(&m, [0.0; 2], [0.2; 2], screen), 40.0);
    // Lying down and seen from the front it is short, but just as wide.
    m[5] = 0.1;
    assert_eq!(projected_em(&m, [0.0; 2], [0.2; 2], screen), 40.0);
    // A quarter turn swaps the sides.
    m[0] = 0.0;
    m[1] = 1.0;
    m[4] = 1.0;
    m[5] = 0.0;
    assert_eq!(projected_em(&m, [0.0; 2], [0.2; 2], screen), 40.0);
    m[15] = -1.0;
    assert!(projected_em(&m, [0.0; 2], [0.2; 2], screen).is_nan());
}

/// Root code bitmask helper for quadratic Bezier root finding.
#[inline]
fn root_code(p1: f32, p2: f32, p3: f32) -> u32 {
    let i1 = (p1.to_bits() >> 31) & 1;
    let i2 = (p2.to_bits() >> 30) & 2;
    let i3 = (p3.to_bits() >> 29) & 4;
    let shift = (i2 & 2) | (i1 & !2);
    let shift = (i3 & 4) | (shift & !4);
    (0x2E74u32 >> shift) & 0x0101
}

/// Horizontal ray crossing solution for quadratic Bezier segment.
fn solve_horizontal(p12: [f32; 4], p3: [f32; 2], a: [f32; 2], b: [f32; 2], line: bool) -> [f32; 2] {
    if line {
        let denom = p12[1] - p3[1];
        let t = if denom.abs() > 1e-7 {
            p12[1] / denom
        } else {
            0.0
        };
        let crossing = p12[0] + (p3[0] - p12[0]) * t;
        return [crossing, crossing];
    }

    let d_sq = b[1] * b[1] - a[1] * p12[1];
    let d = d_sq.max(0.0).sqrt();
    let t = if a[1].abs() > 1.0 / 65536.0 {
        [(b[1] - d) / a[1], (b[1] + d) / a[1]]
    } else if b[1].abs() > 1e-7 {
        let v = p12[1] / (2.0 * b[1]);
        [v, v]
    } else {
        [0.0, 0.0]
    };

    [
        (a[0] * t[0] - 2.0 * b[0]) * t[0] + p12[0],
        (a[0] * t[1] - 2.0 * b[0]) * t[1] + p12[0],
    ]
}

/// Vertical ray crossing solution for quadratic Bezier segment.
fn solve_vertical(p12: [f32; 4], p3: [f32; 2], a: [f32; 2], b: [f32; 2], line: bool) -> [f32; 2] {
    let q = [p12[1], p12[0], p12[3], p12[2]];
    solve_horizontal(q, [p3[1], p3[0]], [a[1], a[0]], [b[1], b[0]], line)
}

/// CPU reference for the analytic coverage the atlas rasterizer evaluates on the GPU:
/// exact subpixel quadratic curve coverage at `sample`.
fn evaluate_glyph_coverage(
    curves: &[[f32; 8]],
    sample: [f32; 2],
    pixels_per_unit: [f32; 2],
) -> f32 {
    let mut xcov = 0.0f32;
    let mut ycov = 0.0f32;
    let mut xwgt = 0.0f32;
    let mut ywgt = 0.0f32;

    for curve in curves {
        let p12 = [
            curve[0] - sample[0],
            curve[1] - sample[1],
            curve[2] - sample[0],
            curve[3] - sample[1],
        ];
        let p3 = [curve[4] - sample[0], curve[5] - sample[1]];
        let b = [p12[2] - p12[0], p12[3] - p12[1]];
        let a = [p3[0] - p12[2] - b[0], p3[1] - p12[3] - b[1]];
        let line = curve[6] == 0.0;

        let code_h = root_code(p12[1], p12[3], p3[1]);
        if code_h != 0 {
            let roots = solve_horizontal(p12, p3, a, b, line);
            let r = [roots[0] * pixels_per_unit[0], roots[1] * pixels_per_unit[0]];
            if (code_h & 1) != 0 {
                xcov += (r[0] + 0.5).clamp(0.0, 1.0);
                xwgt = xwgt.max((1.0 - r[0].abs() * 2.0).clamp(0.0, 1.0));
            }
            if code_h > 1 {
                xcov -= (r[1] + 0.5).clamp(0.0, 1.0);
                xwgt = xwgt.max((1.0 - r[1].abs() * 2.0).clamp(0.0, 1.0));
            }
        }

        let code_v = root_code(p12[0], p12[2], p3[0]);
        if code_v != 0 {
            let roots = solve_vertical(p12, p3, a, b, line);
            let r = [roots[0] * pixels_per_unit[1], roots[1] * pixels_per_unit[1]];
            if (code_v & 1) != 0 {
                ycov -= (r[0] + 0.5).clamp(0.0, 1.0);
                ywgt = ywgt.max((1.0 - r[0].abs() * 2.0).clamp(0.0, 1.0));
            }
            if code_v > 1 {
                ycov += (r[1] + 0.5).clamp(0.0, 1.0);
                ywgt = ywgt.max((1.0 - r[1].abs() * 2.0).clamp(0.0, 1.0));
            }
        }
    }

    let denom = (xwgt + ywgt).max(1.0 / 65536.0);
    let cov = ((xcov * xwgt + ycov * ywgt).abs() / denom).max(xcov.abs().min(ycov.abs()));
    cov.clamp(0.0, 1.0)
}
