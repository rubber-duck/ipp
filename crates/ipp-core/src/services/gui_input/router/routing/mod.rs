//! Physical input state for one router and its exact Host binding contexts.

mod client_input;
mod context;
mod delivery;
mod dispatch;
mod feedback;
mod keys;
mod pointer;
mod queries;
mod scroll;
mod text;

pub(super) use delivery::enqueue;
pub(super) use queries::{
    current_target, live, local_point, locate_control, refresh, semantic_view, surface_lifetimes,
};

use crate::services::gui_input::query::GuiPickingBlocker;
use crate::services::gui_input::router::GuiRoutingDisposition;
use crate::services::gui_input::{
    GuiInputContext, GuiInputError, GuiInputService, GuiInputSession, GuiPointerLease,
};
use crate::systems::canvas::CanvasHitKind;
use crate::systems::gui::local::controls::slider::GuiDialDrag;
use crate::systems::gui::local::{GuiNumberStep, GuiScrollChain};
use crate::systems::gui::presentation::GuiControlObservation;
use crate::{WorldAttachmentToken, WorldPublicationId};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct Target {
    pub(super) control: Arc<GuiControlObservation>,
    pub(super) path: Vec<WorldAttachmentToken>,
    /// Completed provider lifetimes, parallel to path; value edits preserve these fences.
    pub(super) surface_lifetimes: Vec<Option<(u16, u64)>>,
    pub(super) source: WorldPublicationId,
    pub(super) part: CanvasHitKind,
    /// The focus part of a control with several, such as a range's thumb,
    /// that this target names: the focused one, or the one a pointer is
    /// over, presses or drags. None for a control with one part, whose focus
    /// names part 0, and for a pointer over none of a control's parts.
    pub(super) focus_part: Option<u32>,
    /// The step part of a numeric text input a pointer is over or holds;
    /// step parts are no focus parts.
    pub(super) step: Option<GuiNumberStep>,
}

impl Target {
    /// The focus part this target names; 0 for a control with one.
    pub(super) fn focus_part(&self) -> u32 {
        self.focus_part.unwrap_or(0)
    }

    /// Whether `other` names the same control through the same path and the
    /// same focus part.
    pub(super) fn same_stop(&self, other: &Target) -> bool {
        self.control.record.target == other.control.record.target
            && self.path == other.path
            && self.focus_part() == other.focus_part()
    }
}

#[derive(Clone)]
enum Drag {
    Text,
    Content {
        targets: Vec<Target>,
        origin: [f32; 2],
        last: [f32; 2],
        active: bool,
    },
    Slider(f32),
    /// A dial's relative drag.
    Dial(GuiDialDrag),
    /// A drag on a colour control's surface, the focus part it set.
    Color(u32),
    Scroll {
        axis: usize,
        grab: f32,
    },
}

#[derive(Clone)]
struct Pointer {
    target: Target,
    lease: GuiPointerLease,
    pressed: bool,
    tap: bool,
    drag: Option<Drag>,
}

/// Sparse physical interaction state for one exact root binding/context lifetime.
/// No authored values or GUI tree are mirrored here.
pub struct GuiRoutingContext {
    pub(super) session: GuiInputSession,
    pub(super) context: GuiInputContext,
    pointers: BTreeMap<u64, Pointer>,
    /// The keyboard target: the logical focus of the Worlds this context
    /// presents, however it was set.
    pub(super) focus: Option<Target>,
    /// The item this context last made its group's active item, until its
    /// World settles this context's routed work; the GUI System holds the
    /// active item.
    pub(super) active: Option<Target>,
    /// Whether this context routed an edit of the focused numeric text
    /// input's text since it last committed, discarded or left it: Escape's
    /// guide while its World has not applied this context's work, after
    /// which the GUI System's own record decides.
    pub(super) number_edit: bool,
    scroll: Option<GuiScrollChain>,
    blockers: Vec<GuiPickingBlocker>,
    pub(super) queue_owner: u64,
    /// Routed commands not yet settled, by target World.
    pub(super) queued_worlds: Rc<RefCell<BTreeMap<crate::WorldRef, usize>>>,
}

impl GuiRoutingContext {
    /// The explicit picking blockers this context routes against.
    pub(super) fn blockers(&self) -> &[GuiPickingBlocker] {
        &self.blockers
    }

    /// The attachment path of a control a pointer of this context hovers.
    pub(super) fn hovered_path(&self) -> Option<Vec<WorldAttachmentToken>> {
        self.pointers
            .values()
            .find(|active| !active.pressed)
            .or_else(|| self.pointers.values().next())
            .map(|active| active.target.path.clone())
    }
}

/// Host-owned router shared by physical adapters, not a World evaluator.
#[derive(Default)]
pub struct GuiInputRouter {
    pub(super) focus_worlds: super::focus::PresentedWorlds,
    pub(super) service: GuiInputService,
    next_request: u64,
}

type RoutingResult = Result<GuiRoutingDisposition, GuiInputError>;
