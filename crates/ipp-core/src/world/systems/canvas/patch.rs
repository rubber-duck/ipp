//! Patched evaluation: a change that affects neither structure, GUI layout nor
//! layers re-walks only the subtrees of the changed entities and replaces
//! their output in the previous publication in place.
//!
//! Each changed entity's subtree is one contiguous range of the tree-order
//! output its [`CanvasWalkRecord`] marks, and the stack its walk re-enters is
//! seeded from its ancestors' records, so inherited tint, opacity, clip,
//! translation and scale reach every descendant. A paint property write
//! re-reads only its paint instance. The publication's layers and the
//! published index of every entry, hit and overlay stay as they were.
//!
//! The patch walks the whole canvas instead when a changed entity's subtree
//! would resolve to other layers, a paint changed its lifetime, or the
//! re-walked subtree produces a different number of entries, hits, controls or
//! overlays, or an entry on another layer. A re-walk that falls back in the
//! middle has updated retained leaves and parts, which the whole walk then
//! finds unchanged, so it passes on what moved. Under `checked-invariants`
//! every patch is compared with the whole walk of the same state.

use super::system_state::{CanvasWalkRecord, interaction_counts};
use super::update::{
    CanvasOutputChanges, entry_paint, incarnation, paint_instance, paint_instances,
    retained_resources,
};
use super::walk::CanvasWalk;
use super::*;
use crate::systems::SystemRuntimeAccess;
use crate::systems::gui::presentation::{GuiControlObservation, GuiOverlayObservation};
use crate::world::WorldSimulationState;
use crate::{EntityId, OutputRef};
use std::collections::BTreeSet;
use std::sync::Arc;

/// Disjoint changed subtrees in walk order. All roots share one buffer
/// of ancestor positions so many small edits need no per-root allocation.
struct CanvasPatchRoots {
    roots: Vec<CanvasPatchRoot>,
    ancestors: Vec<usize>,
}

struct CanvasPatchRoot {
    position: usize,
    ancestors: std::ops::Range<usize>,
}

/// Replacements one patch stages before it publishes, by published index.
#[derive(Default)]
struct CanvasPatchOutput {
    records: Vec<(usize, CanvasWalkRecord)>,
    entries: Vec<(usize, Arc<CanvasPaintEntry>)>,
    hits: Vec<(usize, CanvasHit)>,
    controls: Vec<(usize, Arc<GuiControlObservation>)>,
    overlays: Vec<(usize, GuiOverlayObservation)>,
    forgotten_parts: Vec<CanvasPrimitiveId>,
    forgotten_controls: Vec<CanvasTarget>,
    bounds: Vec<(EntityId, CanvasBounds)>,
    interaction: [i64; 4],
    /// A replaced entry changed the resource it retains.
    resources: bool,
    web_images: bool,
    /// A replaced entry changed the paint it names.
    paint_targets: bool,
    layout: bool,
    entities: usize,
    primitives: usize,
}

impl CanvasSystem {
    /// Patch the previous publication with the changes since it, or walk the
    /// whole canvas when the patch cannot apply them.
    pub(super) fn patch_canvas(
        &mut self,
        context: &SystemRuntimeAccess<'_>,
        selection: OutputRef,
        extent: [f32; 2],
        density: f32,
    ) {
        let world = &*context.world;
        let Some(plan) = self.patch_roots(world).filter(|_| self.paints_hold(world)) else {
            self.evaluate_canvas(context, selection, extent, density, false);
            return;
        };
        // Plot row hits are independent of ordinary Canvas hit/entry ranges.
        // Rebuild only when a patched subtree contains a chart; other GUI
        // subtrees preserve the incremental patch path and retained Plot hits.
        if self
            .plot
            .and_then(|binding| context.dependency(binding))
            .is_some_and(|plot| {
                plan.roots.iter().any(|root| {
                    let records = &self.state.walk.records;
                    records[root.position..records[root.position].subtree_end]
                        .iter()
                        .any(|record| plot.canvas_charts(record.entity).next().is_some())
                })
            })
        {
            self.evaluate_canvas(context, selection, extent, density, false);
            return;
        }
        #[cfg(feature = "checked-invariants")]
        let whole = CanvasSystem {
            state: self.state.clone(),
            entry_storage: Default::default(),
            layout: self.layout,
            gui: self.gui,
            plot: self.plot,
        };
        let output = match self.patch_walk(context, &plan, extent, density) {
            Ok(output) => output,
            Err(layout_changed) => {
                self.evaluate_canvas(context, selection, extent, density, layout_changed);
                return;
            }
        };
        self.publish_patch(context, selection, extent, density, output);
        #[cfg(feature = "checked-invariants")]
        self.check_patch(whole, context, selection, extent, density);
    }

    /// The outermost changed entities on the walk, whose subtrees resolve to
    /// the layers they had; none when a layer changed.
    fn patch_roots(&self, world: &WorldSimulationState) -> Option<CanvasPatchRoots> {
        let walk = &self.state.walk;
        let mut positions = Vec::with_capacity(self.state.patch.subtrees.len());
        positions.extend(
            self.state
                .patch
                .subtrees
                .iter()
                .filter_map(|entity| walk.positions.get(entity).copied()),
        );
        positions.sort_unstable();

        let mut covered = 0;
        positions.retain(|&position| {
            if position < covered {
                return false;
            }
            covered = walk.records[position].subtree_end;
            true
        });

        let mut roots = Vec::with_capacity(positions.len());
        let mut ancestors = Vec::new();
        for position in positions {
            let first = ancestors.len();
            let mut parent = parent(world, walk.records[position].entity);
            while let Some(entity) = parent {
                ancestors.push(*walk.positions.get(&entity)?);
                parent = self::parent(world, entity);
            }

            // The nearest ancestor comes first. Seeding reverses this range.
            if !self.layers_hold(world, position, ancestors.get(first).copied()) {
                return None;
            }
            roots.push(CanvasPatchRoot {
                position,
                ancestors: first..ancestors.len(),
            });
        }

        Some(CanvasPatchRoots {
            roots,
            ancestors,
        })
    }

    /// Whether every entity of the subtree at walk `root`, under the entity at
    /// walk position `parent`, still resolves to its recorded layer.
    fn layers_hold(
        &self,
        world: &WorldSimulationState,
        root: usize,
        parent: Option<usize>,
    ) -> bool {
        let records = &self.state.walk.records;
        let keys = &self.state.walk.layer_keys;
        let base = parent
            .and_then(|parent| keys.get(parent))
            .cloned()
            .unwrap_or_default();
        let mut path: Vec<(EntityId, super::layers::CanvasLayerKey)> = Vec::new();
        records[root..records[root].subtree_end]
            .iter()
            .enumerate()
            .all(|(offset, record)| {
                let parent = self::parent(world, record.entity);
                while path
                    .last()
                    .is_some_and(|(ancestor, _)| Some(*ancestor) != parent)
                {
                    path.pop();
                }
                let position = root + offset;
                let key =
                    path.last()
                        .map_or(&base, |(_, key)| key)
                        .child(world, record.entity, position);
                let unchanged = keys
                    .get(position)
                    .map_or_else(|| key == Default::default(), |previous| *previous == key);

                // A leaf cannot supply a layer to any later position.
                if record.subtree_end > position + 1 {
                    path.push((record.entity, key));
                }
                unchanged
            })
    }

    /// Whether every changed paint the publication carries keeps its lifetime.
    fn paints_hold(&self, world: &WorldSimulationState) -> bool {
        let Some(publication) = &self.state.publication else {
            return false;
        };
        publication
            .paints
            .iter()
            .filter(|paint| self.state.patch.paints.contains(&paint.target.entity))
            .all(|paint| {
                incarnation(world, paint.target.entity, paint.target.component)
                    == Some(paint.target.incarnation)
            })
    }

    /// Re-walk each root's subtree and stage its replacements; on a change the
    /// patch cannot apply, whether anything walked so far moved.
    fn patch_walk(
        &mut self,
        context: &SystemRuntimeAccess<'_>,
        plan: &CanvasPatchRoots,
        extent: [f32; 2],
        density: f32,
    ) -> Result<CanvasPatchOutput, bool> {
        let inputs = self.walk_inputs(context, extent, density);
        let mut output = CanvasPatchOutput {
            entries: Vec::with_capacity(plan.roots.len()),
            ..Default::default()
        };
        let mut walk = CanvasWalk::default();

        for root in &plan.roots {
            let (start, end, subtree_end) = {
                let record = &self.state.walk.records[root.position];
                (record.start, record.end, record.subtree_end)
            };
            walk.restart(root.position, start);
            for &ancestor in plan.ancestors[root.ancestors.clone()].iter().rev() {
                walk.seed(ancestor, &self.state.walk.records[ancestor]);
            }
            for position in root.position..subtree_end {
                let (entity, layer, priority) = {
                    let record = &self.state.walk.records[position];
                    (record.entity, record.placed.layer, record.placed.priority)
                };
                self.visit(&inputs, &mut walk, position, entity, layer, priority);
            }
            self.unwind(&mut walk, None, subtree_end);
            output.layout |= walk.layout_changed;
            output.entities += subtree_end - root.position;
            output.primitives += walk.entries.len();
            if walk.entries.len() != (end.entries - start.entries) as usize
                || walk.hits.len() != (end.hits - start.hits) as usize
                || walk.controls.len() != (end.controls - start.controls) as usize
                || walk.overlays.len() != (end.overlays - start.overlays) as usize
                || !self.stage(&mut output, &walk)
            {
                return Err(output.layout);
            }

            // A new leaf payload often leaves every inherited placement
            // unchanged. Stage only differences, and keep the old walk intact
            // until every subtree has passed the fallback checks.
            let previous = &self.state.walk.records[root.position..subtree_end];
            for (offset, (before, after)) in previous.iter().zip(walk.records.drain(..)).enumerate()
            {
                if *before == after {
                    continue;
                }

                let old = interaction_counts(before.interaction);
                let new = interaction_counts(after.interaction);
                for flag in 0..4 {
                    output.interaction[flag] += i64::from(new[flag]) - i64::from(old[flag]);
                }
                output.records.push((root.position + offset, after));
            }
            output.bounds.append(&mut walk.bounds);
        }
        Ok(output)
    }

    /// Stage the replacements of one re-walked subtree, whose output has the
    /// recorded lengths; false when an entry, hit or overlay changed layer.
    fn stage(&self, output: &mut CanvasPatchOutput, walk: &CanvasWalk) -> bool {
        let (Some(publication), Some(view)) = (&self.state.publication, self.state.gui.view())
        else {
            return false;
        };
        let order = &self.state.walk;
        let start = walk.records[0].start;

        let mut parts = BTreeSet::new();
        for (index, after) in walk.entries.iter().enumerate() {
            let at = order.entry(start.entries as usize + index);
            let before = &publication.entries[at];
            if before.layer() != after.layer() {
                return false;
            }
            if Arc::ptr_eq(before, after) {
                continue;
            }

            // Only identities displaced from their slot can disappear.
            // A displaced part may still occur elsewhere in this subtree.
            if let Some(id) = part(before)
                && part(after) != Some(id)
            {
                parts.insert(id);
            }
            output.resources |= resource(before) != resource(after);
            output.web_images |=
                super::web_content::image(before) != super::web_content::image(after);
            output.paint_targets |= entry_paint(before) != entry_paint(after);
            output.entries.push((at, after.clone()));
        }
        if !parts.is_empty() {
            for id in walk.entries.iter().filter_map(|entry| part(entry)) {
                parts.remove(&id);
            }
            output.forgotten_parts.extend(parts);
        }

        for (index, after) in walk.hits.iter().enumerate() {
            let at = order.hit(start.hits as usize + index);
            let before = &publication.hits[at];
            if before.layer != after.layer {
                return false;
            }
            if before != after {
                output.hits.push((at, after.clone()));
            }
        }

        let mut controls = BTreeSet::new();
        for (index, after) in walk.controls.iter().enumerate() {
            let at = start.controls as usize + index;
            let before = &view.controls[at];
            if before.hit.target != after.hit.target {
                controls.insert(before.hit.target);
            }
            if before != after {
                output.controls.push((at, after.clone()));
            }
        }
        if !controls.is_empty() {
            for after in &walk.controls {
                controls.remove(&after.hit.target);
            }
            output.forgotten_controls.extend(controls);
        }

        for (index, after) in walk.overlays.iter().enumerate() {
            let at = order.overlay(start.overlays as usize + index);
            let before = &view.overlays[at];
            if before.layer != after.layer {
                return false;
            }
            if before != after {
                output.overlays.push((at, after.clone()));
            }
        }
        true
    }

    /// Publish the staged replacements and re-read changed paints.
    fn publish_patch(
        &mut self,
        context: &SystemRuntimeAccess<'_>,
        selection: OutputRef,
        extent: [f32; 2],
        density: f32,
        output: CanvasPatchOutput,
    ) {
        let world = &*context.world;
        let assets = context.asset_resources();
        let previous = self.state.publication.take().unwrap();
        for (position, record) in output.records {
            self.state.walk.records[position] = record;
        }
        for (count, delta) in self
            .state
            .walk
            .interaction
            .iter_mut()
            .zip(output.interaction)
        {
            *count = u32::try_from(i64::from(*count) + delta).expect("Canvas interaction count");
        }
        self.state
            .gui
            .forget(output.forgotten_parts, output.forgotten_controls);
        self.state.bounds.extend(output.bounds);

        let replaced = output.entries.len();
        let entries = (!output.entries.is_empty()).then(|| {
            let mut indices: Vec<_> = output.entries.iter().map(|(at, _)| *at as u32).collect();
            indices.sort_unstable();
            (
                patched_slice(&previous.entries, output.entries),
                CanvasPaintChanges {
                    base: previous.paint_revision,
                    entries: indices.into(),
                },
            )
        });
        let current = entries
            .as_ref()
            .map_or(&previous.entries, |(entries, _)| entries);

        // A replaced entry naming another paint re-reads every paint;
        // otherwise only the changed paints are read again.
        let mut reread = 0;
        let paints = if output.paint_targets {
            let paints = paint_instances(world, assets, current);
            reread = paints.len();
            paints
        } else {
            previous
                .paints
                .iter()
                .map(|paint| {
                    if !self.state.patch.paints.contains(&paint.target.entity) {
                        return paint.clone();
                    }
                    reread += 1;
                    paint_instance(world, assets, paint.target, Some(paint))
                        .expect("a changed paint kept its lifetime")
                })
                .collect()
        };
        let changed_paints = *paints != *previous.paints;
        let resources = (output.resources
            || (changed_paints
                && paints
                    .iter()
                    .map(|paint| paint.shader)
                    .ne(previous.paints.iter().map(|paint| paint.shader))))
        .then(|| retained_resources(current, &paints))
        .filter(|resources| *resources != previous.resources);

        let web_images = output
            .web_images
            .then(|| super::web_content::retained_images(current))
            .filter(|images| *images != previous.web_images);

        let view = self.state.gui.view().expect("patched canvas view");
        let changed_input =
            !output.hits.is_empty() || !output.controls.is_empty() || !output.overlays.is_empty();
        // A control-only edit still advances the shared input revision.
        let hits = changed_input.then(|| patched_slice(&previous.hits, output.hits));
        let observations = changed_input.then(|| {
            (
                patched_slice(&view.controls, output.controls),
                patched_slice(&view.overlays, output.overlays),
            )
        });

        self.state.work = CanvasWork {
            patched: true,
            entities: output.entities,
            primitives: output.primitives,
            replaced,
            paints: reread,
            ..Default::default()
        };
        let layers = previous.layers.clone();
        let input_revision = self.install(
            selection,
            extent,
            density,
            Some(previous),
            CanvasOutputChanges {
                layout: output.layout,
                entries: entries.map(|(entries, changes)| (entries, Some(changes))),
                hits,
                plot_hits: None,
                layers: &layers,
                interaction: self.state.walk.priority(),
                paints: changed_paints.then(|| paints.into()),
                resources,
                web_images,
            },
        );
        if let Some((controls, overlays)) = observations {
            self.state
                .gui
                .replace_view(selection, input_revision, controls, overlays);
        }
    }

    /// Panic unless the patched state is the state the whole walk of the
    /// same changes evaluates from the state before the patch.
    #[cfg(feature = "checked-invariants")]
    fn check_patch(
        &self,
        mut whole: CanvasSystem,
        context: &SystemRuntimeAccess<'_>,
        selection: OutputRef,
        extent: [f32; 2],
        density: f32,
    ) {
        whole.evaluate_canvas(context, selection, extent, density, false);
        let (patched, walked) = (&self.state, &whole.state);
        let same = |a: &CanvasPublication, b: &CanvasPublication| {
            a == b
                && a.logical_extent == b.logical_extent
                && a.units_per_metre == b.units_per_metre
                && a.entries == b.entries
                && a.hits == b.hits
                && a.plot_hits == b.plot_hits
                && a.layers == b.layers
                && a.paints == b.paints
                && a.paint_changes == b.paint_changes
                && a.resources == b.resources
        };
        assert!(
            match (&patched.publication, &walked.publication) {
                (Some(a), Some(b)) => same(a, b),
                _ => false,
            },
            "checked invariant: a patched canvas publishes what the whole walk publishes\n\
             patched: {:#?}\nwhole: {:#?}",
            patched.publication,
            walked.publication,
        );
        assert!(
            patched.gui.same(&walked.gui),
            "checked invariant: a patched canvas retains the GUI parts and observations of the whole walk"
        );
        assert!(
            patched.leaves == walked.leaves
                && patched.slots == walked.slots
                && patched.walk == walked.walk
                && patched.revision == walked.revision,
            "checked invariant: a patched canvas retains the leaves, slots and walk of the whole walk"
        );
        let written: std::collections::BTreeMap<_, _> = patched.bounds.iter().copied().collect();
        for (entity, bounds) in &walked.bounds {
            let current = written.get(entity).copied().or_else(|| {
                context
                    .world
                    .components
                    .canvas_bounds(entity.index() as usize)
                    .copied()
            });
            assert_eq!(
                current,
                Some(*bounds),
                "checked invariant: a patched canvas writes the bounds the whole walk writes"
            );
        }
    }
}

/// Clone changed slices once into their final storage. Readers holding
/// older publications must continue to see the original elements.
fn patched_slice<T: Clone>(previous: &Arc<[T]>, changes: Vec<(usize, T)>) -> Arc<[T]> {
    let mut result = previous.clone();
    if !changes.is_empty() {
        let slots = Arc::make_mut(&mut result);
        for (index, value) in changes {
            slots[index] = value;
        }
    }
    result
}

fn part(entry: &CanvasPaintEntry) -> Option<CanvasPrimitiveId> {
    match entry {
        CanvasPaintEntry::Primitive {
            primitive,
            ..
        } => Some(primitive.style().identity),
        CanvasPaintEntry::Attachment(_) => None,
    }
}

fn parent(world: &WorldSimulationState, entity: EntityId) -> Option<EntityId> {
    world
        .state
        .links
        .effective(entity)
        .and_then(|link| link.parent)
}

fn resource(entry: &CanvasPaintEntry) -> Option<crate::services::asset_management::AssetKey> {
    match entry {
        CanvasPaintEntry::Primitive {
            primitive,
            ..
        } => primitive.resource(),
        CanvasPaintEntry::Attachment(_) => None,
    }
}
