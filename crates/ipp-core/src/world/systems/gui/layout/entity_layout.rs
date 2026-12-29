use super::update::evaluate;
use crate::systems::canvas::{
    CanvasGeometry, CanvasTarget, logical_extent, prepare_constrained_geometry,
};
use crate::systems::gui::local::controls::identity::component_incarnation;
use crate::systems::{SystemCommitContext, SystemRuntimeAccess};
use crate::{ComponentValue, EntityId, OutputRef, WorldRef};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Derived ordinary-entity geometry, never an authored property or an alternate tree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuiEntityLayout {
    /// Parent-local logical origin before Canvas visual transforms.
    pub origin: [f32; 2],
    /// Settled local logical extent before visual transforms.
    pub size: [f32; 2],
    /// Local padding offset of this entity's own content, after its visual transform.
    /// Outer bounds and clips stay at the entity origin.
    pub content_offset: [f32; 2],
    /// Whether this box clips descendants through the shared Canvas mapping.
    pub clip: bool,
    /// False for invalid layout declarations; descendants cannot fall back to raw placement.
    pub available: bool,
}

/// Observable reason a declared layout branch cannot currently produce content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuiEntityLayoutDiagnostic {
    /// The existing bounded GUI constraint policy was exceeded, not a core-tree failure.
    DepthLimit {
        /// First entity outside the supported constraint depth.
        entity: EntityId,
        /// Maximum supported managed-layout depth, with the layout root at zero.
        limit: usize,
    },
    /// A single-child container has additional children; their branches are suppressed.
    ExtraChild {
        /// The excluded child, still present in the authoritative core tree.
        entity: EntityId,
    },
}

/// Actual ordinary-layout work, excluding raw Canvas preparation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GuiEntityLayoutWork {
    /// Canvas evaluations repeated because a layout, content, extent or resource input changed.
    pub reflows: u64,
    /// Managed entities visited by those constraint passes, including unavailable branches.
    pub visited_entities: u64,
    /// Successful calls to the shared text measurement algorithm.
    pub text_measurements: u64,
    /// Text runs retained without measurement during constraint passes.
    pub reused_texts: u64,
}

impl GuiEntityLayoutWork {
    fn accumulate(&mut self, work: Self) {
        self.reflows += work.reflows;
        self.visited_entities += work.visited_entities;
        self.text_measurements += work.text_measurements;
        self.reused_texts += work.reused_texts;
    }
}

/// Current-pass and cumulative ordinary-layout work counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GuiEntityLayoutStatistics {
    /// Work of the latest scheduled pass, zero on unchanged or visual-only passes.
    pub latest: GuiEntityLayoutWork,
    /// Work since this System instance was created.
    pub total: GuiEntityLayoutWork,
}

/// Only the last constraint is retained. An overlay measured at several
/// widths may depend on the first result when choosing its side.
pub(super) struct GuiTextConstraint {
    pub width: f32,
    pub repeated: bool,
}

/// Geometry invalidation within one update. A measurement already made while
/// checking a text edit is reusable in a subsequent reflow at the same width.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GuiGeometryChange {
    Dirty,
    RetainedText,
    MeasuredText,
}

pub(in crate::world::systems) struct GuiEntityLayoutView {
    pub revision: u64,
    pub extent: [f32; 2],
    pub density: f32,
    pub placements: BTreeMap<EntityId, GuiEntityLayout>,
    /// Shared background paint rectangles in each participating entity's local space.
    pub joined_backgrounds: BTreeMap<EntityId, [f32; 4]>,
    pub geometry: BTreeMap<(EntityId, u16), Option<CanvasGeometry>>,
    pub(super) text_constraints: BTreeMap<EntityId, GuiTextConstraint>,
    pub control_labels:
        BTreeMap<EntityId, super::super::presentation::measurement::GuiControlLabel>,
    /// Scroll geometry and normalized positions written to the controls' fields.
    pub scrolls: BTreeMap<EntityId, super::scroll_layout::GuiScrollLayout>,
    /// Every overlay the pass found, shown or not, with its placement inputs.
    pub overlays: Vec<super::overlay_placement::GuiOverlayLayout>,
    pub diagnostics: Vec<GuiEntityLayoutDiagnostic>,
    pub work: GuiEntityLayoutWork,
}

#[derive(Default)]
pub(super) struct GuiEntityLayoutState {
    pub view: Option<Arc<GuiEntityLayoutView>>,
    dirty: BTreeSet<EntityId>,
    /// Controls whose fields changed; their scope reflows only if what their
    /// measurement reads changed.
    label_dirty: BTreeSet<EntityId>,
    geometry_dirty: BTreeMap<EntityId, GuiGeometryChange>,
    structure_dirty: bool,
    resources_dirty: bool,
    initialized: bool,
    revision: u64,
    text_revision: u64,
    native_entity: Option<EntityId>,
    /// Whether the latest pass evaluated the canvas, whose scroll fields are written.
    evaluated: bool,
    statistics: GuiEntityLayoutStatistics,
}

pub(in crate::world::systems::gui) fn entity_layout_input(component: u16) -> bool {
    crate::systems::surface::is_provider(component)
        || matches!(
            component,
            ComponentValue::GUI_LAYOUT
                | ComponentValue::CANVAS_BOX
                | ComponentValue::CANVAS_TEXT
                | ComponentValue::CANVAS_GLYPH_RUN
                | ComponentValue::CANVAS_DRAWING
                | ComponentValue::CANVAS_BITMAP
                | ComponentValue::CANVAS_HTML
                | ComponentValue::GUI_BUTTON
                | ComponentValue::GUI_CHECKBOX
                | ComponentValue::GUI_SLIDER
                | ComponentValue::GUI_TEXT_INPUT
                | ComponentValue::GUI_COLOR
                | ComponentValue::GUI_FONT
                | ComponentValue::GUI_METRICS
                | ComponentValue::GUI_SKIN
                | ComponentValue::GUI_SCROLL_VIEW
                | ComponentValue::GUI_VIRTUAL_LIST
                | ComponentValue::GUI_VIRTUAL_ITEM
                | ComponentValue::GUI_OVERLAY
        )
}

/// Control components whose value fields do not affect layout; only a change
/// of what their measurement reads, the label or the presentation (a slider's
/// axis, a colour control's alpha rail), reflows their scope.
fn label_input(component: u16) -> bool {
    matches!(
        component,
        ComponentValue::GUI_SKIN
            | ComponentValue::GUI_BUTTON
            | ComponentValue::GUI_CHECKBOX
            | ComponentValue::GUI_SLIDER
            | ComponentValue::GUI_TEXT_INPUT
            | ComponentValue::GUI_COLOR
    )
}

impl GuiEntityLayoutState {
    pub fn dirty(&mut self, entity: EntityId, component: u16) {
        if matches!(
            component,
            ComponentValue::GUI_METRICS | ComponentValue::PRESENTATION_GATE
        ) {
            self.structure_dirty = true;
        }
        if label_input(component) {
            self.label_dirty.insert(entity);
        } else if entity_layout_input(component) {
            self.dirty.insert(entity);
        }
        if matches!(
            component,
            ComponentValue::CANVAS_BOX
                | ComponentValue::CANVAS_TEXT
                | ComponentValue::CANVAS_GLYPH_RUN
                | ComponentValue::CANVAS_DRAWING
                | ComponentValue::CANVAS_BITMAP
                | ComponentValue::CANVAS_HTML
        ) {
            self.geometry_dirty.insert(entity, GuiGeometryChange::Dirty);
        }
    }

    pub fn resources_changed(&mut self) {
        self.resources_dirty = true;
    }

    pub fn before_commit(&mut self, context: &mut SystemCommitContext<'_>) {
        for entity in context.changed_entity_links() {
            self.structure_dirty = true;
            self.dirty.insert(entity);
        }
        for (entity, component) in context.changed_components() {
            let retained = context.retains_component(entity, component);
            if component == ComponentValue::CANVAS_TEXT && retained {
                // A structural or numeric edit in the same frame wins.
                self.geometry_dirty
                    .entry(entity)
                    .or_insert(GuiGeometryChange::RetainedText);
            } else if label_input(component) && !retained {
                self.dirty.insert(entity);
            } else {
                self.dirty(entity, component);
            }
        }
    }

    pub fn update(
        &mut self,
        context: &SystemRuntimeAccess<'_>,
        gui: Option<&super::super::GuiSystem>,
    ) {
        self.statistics.latest = Default::default();

        let world = &*context.world;
        let text_revision = gui.map_or(0, super::super::GuiSystem::local_text_revision);
        let native_entity = gui.and_then(super::super::GuiSystem::native_text_entity);
        if text_revision != self.text_revision || native_entity != self.native_entity {
            self.label_dirty.extend(self.native_entity);
            self.label_dirty.extend(native_entity);
        }
        self.text_revision = text_revision;
        self.native_entity = native_entity;
        let initial = !self.initialized;
        for entity in std::mem::take(&mut self.label_dirty) {
            if !self.dirty.contains(&entity)
                && world.state.entities.contains_key(&entity)
                && self.label_changed(context, gui, entity)
            {
                self.dirty.insert(entity);
            }
        }
        // Focus that moved into a scroll view at this frame's mutation
        // boundary reveals its control in this pass.
        let reveal = gui
            .and_then(super::super::GuiSystem::reveal_target)
            .filter(|target| world.state.entities.contains_key(target))
            .and_then(|target| super::reveal::GuiReveal::new(world, target));
        let dirty = self.structure_dirty || !self.dirty.is_empty() || reveal.is_some();
        self.evaluated = false;
        let overlays_moved = !dirty && self.overlays_moved(context);
        // The layout reads the canvas state the Canvas System committed at the
        // mutation boundary; the canvas evaluates after this pass.
        let selection = OutputRef::canvas(WorldRef {
            id: world.id,
            incarnation: world.identity,
        });
        let extent = context.canvas_state().and_then(|canvas| {
            Some((
                logical_extent(canvas, selection, context.frame_context())?,
                canvas.units_per_metre,
            ))
        });
        match extent {
            None => self.view = None,
            Some((extent, density)) => {
                let reflow = initial
                    || self.resources_dirty
                    || dirty
                    || overlays_moved
                    || self
                        .view
                        .as_ref()
                        .is_none_or(|view| view.extent != extent || view.density != density);

                if reflow || (!self.geometry_dirty.is_empty() && !self.refresh_text(context)) {
                    self.revision = self
                        .revision
                        .checked_add(1)
                        .expect("GUI layout revision exhausted");
                    let view = evaluate(
                        context,
                        extent,
                        density,
                        self.view.as_deref(),
                        &self.geometry_dirty,
                        self.resources_dirty,
                        self.revision,
                        gui,
                        reveal.as_ref(),
                    );
                    self.statistics.latest.accumulate(view.work);
                    self.view = Some(Arc::new(view));
                    self.evaluated = true;
                }

                #[cfg(feature = "checked-invariants")]
                if !self.evaluated && !self.geometry_dirty.is_empty() {
                    let view = self.view.as_deref().unwrap();
                    let whole = evaluate(
                        context,
                        extent,
                        density,
                        Some(view),
                        &self.geometry_dirty,
                        true,
                        self.revision,
                        gui,
                        None,
                    );
                    assert_eq!(view.placements, whole.placements);
                    assert_eq!(view.geometry, whole.geometry);
                    assert_eq!(view.joined_backgrounds, whole.joined_backgrounds);
                    assert_eq!(view.scrolls, whole.scrolls);
                }

                self.statistics.total.accumulate(self.statistics.latest);
            }
        }
        self.dirty.clear();
        self.geometry_dirty.clear();
        self.structure_dirty = false;
        self.resources_dirty = false;
        self.initialized = true;
    }

    /// Refresh the measured glyph runs without changing the placement revision.
    /// Canvas already tracks the edited leaves independently. Its patch walk
    /// will use the new geometry, including the usual bounds and hit checks.
    fn refresh_text(&mut self, context: &SystemRuntimeAccess<'_>) -> bool {
        let Some(view) = self.view.as_mut().and_then(Arc::get_mut) else {
            return false;
        };

        let world = &*context.world;
        let component = ComponentValue::CANVAS_TEXT;

        for (&entity, change) in &mut self.geometry_dirty {
            let Some(constraint) = view.text_constraints.get(&entity) else {
                return false;
            };
            if *change != GuiGeometryChange::RetainedText || constraint.repeated {
                return false;
            }
            let Some(incarnation) = component_incarnation(&world.state, entity, component) else {
                return false;
            };
            let Some(slot) = view.geometry.get_mut(&(entity, component)) else {
                return false;
            };
            let Some(CanvasGeometry::Glyphs {
                size: old,
                ..
            }) = slot.as_ref()
            else {
                return false;
            };

            let Some(
                next @ CanvasGeometry::Glyphs {
                    size: new,
                    ..
                },
            ) = prepare_constrained_geometry(
                world,
                context.asset_resources(),
                CanvasTarget {
                    entity,
                    component,
                    incarnation,
                },
                constraint.width,
            )
            else {
                return false;
            };

            // A fixed box overrides both natural axes in visit_box. For other
            // boxes insist on exactly the same intrinsic measurement.
            let stable = *old == new
                || world
                    .components
                    .gui_layout(entity.index() as usize)
                    .is_some_and(|style| style.width >= 0.0 && style.height >= 0.0);

            *slot = Some(next);
            *change = GuiGeometryChange::MeasuredText;
            self.statistics.latest.text_measurements += 1;

            // A later failure can still use the freshly measured geometry in
            // the full pass, provided its width constraint has not changed.
            if !stable {
                return false;
            }
        }
        true
    }

    /// Whether an overlay's placement inputs changed since the last pass: it
    /// opened, closed or was raised or lowered, or the box it is placed
    /// against moved in the canvas. Only canvases with overlays check.
    fn overlays_moved(&self, context: &SystemRuntimeAccess<'_>) -> bool {
        self.view.as_ref().is_some_and(|view| {
            view.overlays.iter().any(|overlay| {
                super::overlay_placement::GuiOverlayInputs::read(
                    context.world,
                    &view.placements,
                    view.extent,
                    overlay.entity,
                    overlay.parent,
                ) != overlay.inputs
            })
        })
    }

    /// Whether a control's label text differs from its last measurement.
    fn label_changed(
        &self,
        context: &SystemRuntimeAccess<'_>,
        gui: Option<&super::super::GuiSystem>,
        entity: EntityId,
    ) -> bool {
        let Some(gui) = gui else {
            return false;
        };
        let current = super::super::presentation::measurement::label_inputs(context, gui, entity);
        let previous = self
            .view
            .as_ref()
            .and_then(|view| view.control_labels.get(&entity));
        match (current, previous) {
            (Some((text, axis, steps, masked, multiline)), Some(previous)) => {
                !previous.measures(&text, axis, steps, masked, multiline)
                    || previous.metrics
                        != super::super::presentation::GuiMetrics::resolve(
                            context.world,
                            entity,
                            previous.font_size,
                        )
            }
            (None, None) => false,
            _ => true,
        }
    }

    /// Write the scroll geometry and normalized positions of the latest pass
    /// to the controls' fields.
    pub fn write_scroll_fields(
        &self,
        components: &mut crate::components::registry::ComponentStorage,
        state: &crate::world::WorldEntityState,
    ) {
        let Some(view) = self.view.as_ref().filter(|_| self.evaluated) else {
            return;
        };
        for (&entity, scroll) in &view.scrolls {
            if component_incarnation(state, entity, scroll.component) == Some(scroll.incarnation) {
                scroll.write(components, entity);
            }
        }
    }

    pub fn snapshot(&self, entity: EntityId) -> Option<GuiEntityLayout> {
        self.view.as_ref()?.placements.get(&entity).copied()
    }
}

impl crate::WorldContext<'_> {
    /// Last evaluated ordinary layout. Querying does not require presentation or mutate layout.
    pub fn gui_entity_layout(&self, entity: EntityId) -> Option<GuiEntityLayout> {
        self.system::<super::GuiLayoutSystem>(super::GuiLayoutSystem::ID)?
            .entity_layout
            .snapshot(entity)
    }

    /// Diagnostics from the last completed constraint evaluation of the canvas.
    pub fn gui_entity_layout_diagnostics(&self) -> Option<&[GuiEntityLayoutDiagnostic]> {
        Some(
            &self
                .system::<super::GuiLayoutSystem>(super::GuiLayoutSystem::ID)?
                .entity_layout
                .view
                .as_ref()?
                .diagnostics,
        )
    }

    /// Actual constraint and text work, read on demand without hot-path logs.
    pub fn gui_entity_layout_statistics(&self) -> Option<GuiEntityLayoutStatistics> {
        Some(
            self.system::<super::GuiLayoutSystem>(super::GuiLayoutSystem::ID)?
                .entity_layout
                .statistics,
        )
    }
}

#[cfg(test)]
#[path = "entity_layout_tests.rs"]
mod tests;
