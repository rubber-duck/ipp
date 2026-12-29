//! Retained instance streams for analytic Surface glyph runs.
//!
//! Text that the glyph atlas cannot serve (below or above the atlas band range,
//! or while its entries are still populating) draws
//! each glyph from its font's quadratic curves as one instance. RenderService keeps
//! bounded groups of adjacent runs resident between frames, keyed by World,
//! Surface and the first primitive identity. Each member keeps its own hash.
//! Unchanged groups upload nothing. A reusable Surface paint revision also
//! avoids hashing runs whose placement in the group did not change.
//!
//! Streams follow the retained Surface lifecycle in [`super::surface_paint`]:
//! a completed frame releases the streams of destroyed Surfaces and those a
//! submitted Surface no longer draws analytically, culled or cache-reused Surfaces
//! keep theirs, and context loss, unload and forgetting the World release all.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use super::super::device::SurfacePathInstance;
use super::surface_paint::{RetainedSurfaceSubmission, SurfacePaint};
use crate::services::render::statistics::RenderFrameWork;
use crate::{RenderDevice, RenderError};
use ipp_core::EntityId;
use ipp_core::services::asset_management::AssetKey;
use ipp_core::systems::canvas::{CanvasClip, CanvasGlyph, CanvasPrimitiveId, CanvasPrimitiveStyle};

/// Bytes the device packs per analytic instance: sixteen `f32` lanes.
pub const ANALYTIC_INSTANCE_BYTES: usize = 16 * std::mem::size_of::<f32>();

/// Evaluated inputs of one analytic glyph run.
#[derive(Clone, Copy, Debug)]
pub struct AnalyticGlyphRun<'a> {
    /// Retained Surface key; a Canvas output uses [`CANVAS_SURFACE`](super::surface_paint::CANVAS_SURFACE).
    pub entity: EntityId,
    /// Evaluated style carrying the stable primitive identity.
    pub style: CanvasPrimitiveStyle,
    /// Effective clip rectangle in Surface metres.
    pub clip: CanvasClip,
    /// Ready font asset incarnation; its curves and bounds are immutable.
    pub font_key: AssetKey,
    /// Identity of the packed font descriptors used by the instance stream.
    pub layout: u64,
    /// Metres per em.
    pub font_size: f32,
    /// Positioned glyphs in painter order.
    pub glyphs: &'a [CanvasGlyph],
}

impl AnalyticGlyphRun<'_> {
    /// Hash every input that shapes the run's instances.
    fn hash(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        hasher.write_u64(self.font_key.to_u64());
        hasher.write_u32(self.font_size.to_bits());
        for lane in self
            .clip
            .iter()
            .chain(&self.style.position)
            .chain(&self.style.scale)
            .chain(&self.style.color)
        {
            hasher.write_u32(lane.to_bits());
        }
        hasher.write_u32(self.style.opacity.to_bits());

        for glyph in self.glyphs {
            hasher.write_u32(glyph.glyph_id);
            hasher.write_u32(glyph.position[0].to_bits());
            hasher.write_u32(glyph.position[1].to_bits());
            glyph
                .color
                .map(|color| color.map(f32::to_bits))
                .hash(&mut hasher);
        }

        hasher.finish()
    }
}

const MAX_RUNS: usize = 32;

/// One ordered group of runs sharing a draw and an instance stream.
struct RetainedAnalyticRun<D: RenderDevice> {
    /// `None` while the run has no visible instance.
    stream: Option<D::SurfaceInstances>,
    members: Vec<(CanvasPrimitiveId, u64)>,
    /// Split after two edits with the same boundary between changed and
    /// unchanged members. The limit dies with this retained stream.
    limit: usize,
    candidate: Option<usize>,
    layout: u64,
    /// Surface paint revision of the member hashes; zero when unknown.
    revision: u64,
    instances: u32,
    bytes: usize,
    /// Frame that last drew the run analytically.
    seen: u64,
}

/// Retained analytic glyph instance streams of one World.
pub struct AnalyticGlyphCache<D: RenderDevice> {
    device: Rc<RefCell<D>>,
    runs: BTreeMap<(EntityId, CanvasPrimitiveId), RetainedAnalyticRun<D>>,
    /// Sum of `bytes` over every retained stream.
    resident: usize,
    frame: u64,
}

impl<D: RenderDevice> AnalyticGlyphCache<D> {
    /// Create an empty cache bound to `device`.
    pub fn new(device: Rc<RefCell<D>>) -> Self {
        Self {
            device,
            runs: BTreeMap::new(),
            resident: 0,
            frame: 0,
        }
    }

    /// Resident bytes of every retained instance stream.
    pub fn resident_bytes(&self) -> usize {
        self.resident
    }

    /// Release every retained stream.
    pub fn clear(&mut self) {
        let mut device = self.device.borrow_mut();
        for (_, run) in std::mem::take(&mut self.runs) {
            if let Some(stream) = run.stream {
                device.delete_surface_instances(stream);
            }
        }
        self.resident = 0;
    }

    /// Avoid repeatedly uploading a static prefix or suffix alongside live text.
    pub fn group_limit(&self, entity: EntityId, first: CanvasPrimitiveId) -> usize {
        self.runs
            .get(&(entity, first))
            .map_or(MAX_RUNS, |run| run.limit)
    }

    /// Draw a nonempty sequence of compatible runs, packing its instances
    /// only when membership, a member's inputs or the font atlas changed.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_runs<'a>(
        &mut self,
        program: &D::Program,
        path: &D::SurfacePath,
        runs: impl ExactSizeIterator<Item = (AnalyticGlyphRun<'a>, SurfacePaint)> + Clone,
        mvp: &[f32; 16],
        scratch: &mut Vec<SurfacePathInstance>,
        build: impl Fn(&mut Vec<SurfacePathInstance>, &AnalyticGlyphRun<'a>),
        stats: &mut RenderFrameWork,
    ) -> Result<(), RenderError> {
        let (first, paint) = runs.clone().next().expect("nonempty glyph batch");
        let key = (first.entity, first.style.identity);
        let retained = self.runs.entry(key).or_insert_with(|| RetainedAnalyticRun {
            stream: None,
            members: Vec::with_capacity(runs.len()),
            limit: MAX_RUNS,
            candidate: None,
            revision: 0,
            layout: 0,
            instances: 0,
            bytes: 0,
            seen: self.frame,
        });

        let mut changed = retained.layout != first.layout || retained.members.len() != runs.len();
        // Contiguous entries with unchanged paint, head and length have
        // identical membership even if other groups moved to the atlas.
        if changed || !paint.reusable || paint.revision != retained.revision {
            let mut same_group = !changed;
            let mut first_changed = false;
            let mut split = None;
            retained.members.truncate(runs.len());
            for (index, (run, member_paint)) in runs.clone().enumerate() {
                let identity = run.style.identity;
                let edited = if let Some((previous, hash)) = retained.members.get_mut(index) {
                    if *previous == identity && member_paint.reuses(retained.revision) {
                        false
                    } else {
                        stats.statistics.gui_hashes += 1;
                        let next = run.hash();
                        same_group &= *previous == identity;
                        let edited = *previous != identity || *hash != next;
                        (*previous, *hash) = (identity, next);
                        edited
                    }
                } else {
                    stats.statistics.gui_hashes += 1;
                    retained.members.push((identity, run.hash()));
                    true
                };
                changed |= edited;
                if index == 0 {
                    first_changed = edited;
                } else if edited != first_changed && split.is_none() {
                    split = Some(index);
                }
            }

            // Do not change membership mid-draw or partition on a transient
            // atlas transition. The next traversal consumes any shorter prefix.
            if !same_group {
                retained.candidate = None;
            } else if changed {
                if let Some(boundary) = split
                    && retained.candidate == split
                {
                    retained.limit = boundary;
                }
                retained.candidate = split;
            }
        }

        retained.layout = first.layout;
        retained.revision = paint.revision;
        retained.seen = self.frame;
        if changed {
            scratch.clear();
            for (run, _) in runs {
                build(scratch, &run);
            }
            self.replace(key, path, scratch, stats)?;
        }

        let retained = self.runs.get(&key).expect("retained analytic group");
        let Some(stream) = &retained.stream else {
            return Ok(());
        };

        let clip = first.clip;
        self.device
            .borrow_mut()
            .draw_surface_instances(program, path, stream, mvp, &clip, 0)?;
        stats.draw(retained.instances * 2);
        Ok(())
    }

    /// Replace the complete instance stream, leaving submitted storage valid.
    fn replace(
        &mut self,
        key: (EntityId, CanvasPrimitiveId),
        path: &D::SurfacePath,
        scratch: &[SurfacePathInstance],
        stats: &mut RenderFrameWork,
    ) -> Result<(), RenderError> {
        let retained = self.runs.get_mut(&key).expect("retained analytic group");
        self.resident -= retained.bytes;
        retained.bytes = 0;
        retained.instances = 0;

        let mut device = self.device.borrow_mut();
        if scratch.is_empty() {
            if let Some(stream) = retained.stream.take() {
                device.delete_surface_instances(stream);
            }
            return Ok(());
        }

        let replaced = match retained.stream.as_mut() {
            Some(stream) => device.update_surface_instances(stream, path, scratch),
            None => device
                .create_surface_instances(path, scratch)
                .map(|stream| retained.stream = Some(stream)),
        };
        if let Err(error) = replaced {
            // A failed replacement leaves the stream's contents unknown; release it
            // so no later frame draws stale instances.
            if let Some(stream) = self.runs.remove(&key).and_then(|run| run.stream) {
                device.delete_surface_instances(stream);
            }
            return Err(error);
        }

        let bytes = scratch.len() * ANALYTIC_INSTANCE_BYTES;
        retained.instances = scratch.len() as u32;
        retained.bytes = bytes;
        self.resident += bytes;
        stats.uploaded(bytes);
        Ok(())
    }

    /// End-of-frame maintenance: release streams of destroyed Surfaces and those a
    /// submitted Surface no longer draws analytically.
    ///
    /// `surfaces` is `None` when submission did not complete; every stream is kept.
    pub fn finish_frame(&mut self, surfaces: Option<&RetainedSurfaceSubmission<'_>>) {
        if let Some(surfaces) = surfaces {
            let frame = self.frame;
            let mut device = self.device.borrow_mut();
            let resident = &mut self.resident;
            self.runs.retain(|&(entity, _), run| {
                if !surfaces.is_stale(entity, run.seen == frame) {
                    return true;
                }

                *resident -= run.bytes;
                if let Some(stream) = run.stream.take() {
                    device.delete_surface_instances(stream);
                }
                false
            });
        }

        self.frame += 1;
    }
}

impl<D: RenderDevice> Drop for AnalyticGlyphCache<D> {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
#[path = "analytic_glyphs_tests.rs"]
mod tests;
