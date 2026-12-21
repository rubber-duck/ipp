//! Resolve published controls, completed attachment paths and pointer hits.

use super::{GuiRoutingContext, Target};
use crate::services::gui_input::GuiInputError;
use crate::services::gui_input::query::{
    GuiPickingBlocker, GuiQueryBlockReason, GuiQueryOptions, GuiQueryOutcome,
    project_composed_point, query_composed_input,
};
use crate::services::gui_input::router::GuiPhysicalInput;
use crate::systems::canvas::{CanvasHitKind, CanvasSystem};
use crate::systems::gui::local::GuiEntityTarget;
use crate::systems::gui::presentation::{
    GuiCanvasPublication, GuiCanvasSemanticView, GuiControlObservation,
};
use crate::{
    HostRuntime, ViewDescriptor, ViewQueryTarget, WorldAttachmentToken, WorldPublicationId,
};
use std::sync::Arc;

pub(in super::super) fn live(
    host: &HostRuntime,
    world: crate::WorldRef,
) -> Result<(), GuiInputError> {
    if host.world_ref(world.id()) == Some(world) {
        Ok(())
    } else {
        Err(GuiInputError::Unavailable)
    }
}

/// Provider lifetimes along one completed path, without retaining historical geometry.
pub(in super::super) fn surface_lifetimes(
    host: &HostRuntime,
    source: WorldPublicationId,
    path: &[WorldAttachmentToken],
) -> Result<Vec<Option<(u16, u64)>>, GuiInputError> {
    surface_lifetime_iter(host, source, path)?.collect()
}

type SurfaceLifetime = Option<(u16, u64)>;

fn surface_lifetime_iter<'a>(
    host: &'a HostRuntime,
    source: WorldPublicationId,
    path: &'a [WorldAttachmentToken],
) -> Result<impl Iterator<Item = Result<SurfaceLifetime, GuiInputError>> + 'a, GuiInputError> {
    let mut publication = host.publication(source).ok_or(GuiInputError::StalePath)?;
    Ok(path.iter().map(move |token| {
        let edge = publication
            .attachments
            .iter()
            .find(|edge| edge.token == *token)
            .ok_or(GuiInputError::StalePath)?;
        let lifetime = match edge.mode {
            crate::WorldAttachmentMode::Spatial => None,
            _ => Some((
                edge.surface_geometry
                    .as_ref()
                    .ok_or(GuiInputError::StalePath)?
                    .component(),
                edge.surface_incarnation.ok_or(GuiInputError::StalePath)?,
            )),
        };
        publication = host
            .attached_publication(edge)
            .ok_or(GuiInputError::StalePath)?;
        Ok(lifetime)
    }))
}

/// Validate idle focus/pointer ownership without constructing another owned target.
fn current_control(
    host: &HostRuntime,
    view: ViewDescriptor,
    target: &Target,
) -> Result<Arc<GuiControlObservation>, GuiInputError> {
    if target.path.len() != target.surface_lifetimes.len() {
        return Err(GuiInputError::StalePath);
    }
    for (current, expected) in
        surface_lifetime_iter(host, view.publication, &target.path)?.zip(&target.surface_lifetimes)
    {
        if current? != *expected {
            return Err(GuiInputError::StalePath);
        }
    }
    let control = locate_control(host, view, &target.path, target.control.record.target)?;
    if control.input_binding != target.control.input_binding {
        return Err(GuiInputError::StalePath);
    }
    Ok(control)
}

pub(in super::super) fn refresh(
    host: &HostRuntime,
    view: ViewDescriptor,
    target: &Target,
) -> Result<Target, GuiInputError> {
    let control = current_control(host, view, target)?;
    // A control that lost the named part, as a range made a single slider,
    // keeps its last part, or names none.
    let parts = control.record.focus_parts;
    let focus_part = target
        .focus_part
        .filter(|_| parts > 1)
        .map(|part| part.min(parts - 1));
    // A control that lost its step parts names none.
    let step = target
        .step
        .filter(|_| control.number.is_some_and(|number| number.steps.is_some()));
    Ok(Target {
        control,
        path: target.path.clone(),
        surface_lifetimes: target.surface_lifetimes.clone(),
        source: view.publication,
        part: target.part.clone(),
        focus_part,
        step,
    })
}

/// The completed observation of control `target` through attachment `path`
/// of `view`.
pub(in super::super) fn locate_control(
    host: &HostRuntime,
    view: ViewDescriptor,
    path: &[WorldAttachmentToken],
    target: GuiEntityTarget,
) -> Result<Arc<GuiControlObservation>, GuiInputError> {
    semantic_view(host, view, path)?
        .controls
        .iter()
        .find(|control| control.record.target == target)
        .cloned()
        .ok_or(GuiInputError::Unavailable)
}

/// The completed control observations of the canvas reached through
/// attachment `path` of `view`.
pub(in super::super) fn semantic_view(
    host: &HostRuntime,
    view: ViewDescriptor,
    path: &[WorldAttachmentToken],
) -> Result<Arc<GuiCanvasSemanticView>, GuiInputError> {
    let mut publication = host
        .publication(view.publication)
        .ok_or(GuiInputError::StalePath)?;
    let mut output = view.output;
    for token in path {
        let edge = publication
            .attachments
            .iter()
            .find(|edge| edge.token == *token)
            .ok_or(GuiInputError::StalePath)?;
        publication = host
            .attached_publication(edge)
            .ok_or(GuiInputError::StalePath)?;
        if edge.mode != crate::WorldAttachmentMode::Spatial {
            output = edge.output.ok_or(GuiInputError::StalePath)?;
        }
    }
    // The path is still live, so a missing Canvas scope or control means the
    // target itself was removed: its input is reported unavailable (gui.md).
    publication
        .chunk(CanvasSystem::ID)
        .and_then(|chunk| chunk.data::<GuiCanvasPublication>())
        .and_then(|gui| gui.views.get(&output))
        .cloned()
        .ok_or(GuiInputError::Unavailable)
}

pub(in super::super) fn current_target(
    host: &HostRuntime,
    view: ViewDescriptor,
    target: &Target,
) -> Result<(), GuiInputError> {
    live(host, view.output.world())?;
    live(host, target.control.record.target.world)?;
    for token in &target.path {
        live(host, token.parent())?;
    }
    let current = current_control(host, view, target)?;
    if !current.available
        || !current.hit.eligible
        || host
            .world_fault(current.record.target.world)
            .ok()
            .flatten()
            .is_some()
    {
        return Err(GuiInputError::Unavailable);
    }
    Ok(())
}

pub(super) fn picking_blocked(
    host: &HostRuntime,
    query: ViewQueryTarget,
    input: &GuiPhysicalInput,
    context: &GuiRoutingContext,
) -> Result<bool, GuiInputError> {
    let blockers = &context.blockers;
    if blockers.is_empty() {
        return Ok(false);
    }
    let point = match input {
        GuiPhysicalInput::PointerDown {
            point,
            ..
        }
        | GuiPhysicalInput::Wheel {
            point,
            ..
        } => *point,
        GuiPhysicalInput::PointerUp {
            point,
            pointer,
            ..
        } if !context
            .pointers
            .get(pointer)
            .is_some_and(|active| active.pressed) =>
        {
            *point
        }
        _ => return Ok(false),
    };
    let result = query_composed_input(
        host,
        query,
        point,
        GuiQueryOptions {
            blockers,
        },
    )
    .map_err(|_| GuiInputError::StaleContext)?;
    Ok(matches!(
        result.outcome,
        GuiQueryOutcome::Blocked {
            reason: GuiQueryBlockReason::PickingGeometry,
            ..
        }
    ))
}

/// What a point selects: an eligible control, panel content without one, or
/// nothing that stops the input from reaching the scene.
pub(super) enum Located {
    Target(Target),
    Panel,
    Miss,
}

pub(super) fn hit(
    host: &HostRuntime,
    query: ViewQueryTarget,
    point: [f32; 2],
    blockers: &[GuiPickingBlocker],
) -> Result<Option<Target>, GuiInputError> {
    Ok(match locate(host, query, point, blockers)? {
        Located::Target(target) => Some(target),
        Located::Panel | Located::Miss => None,
    })
}

pub(super) fn locate(
    host: &HostRuntime,
    query: ViewQueryTarget,
    point: [f32; 2],
    blockers: &[GuiPickingBlocker],
) -> Result<Located, GuiInputError> {
    if point.iter().any(|coordinate| !coordinate.is_finite()) {
        return Err(GuiInputError::Unavailable);
    }
    if point
        .iter()
        .any(|coordinate| !(0.0..=1.0).contains(coordinate))
    {
        return Ok(Located::Miss);
    }
    let result = query_composed_input(
        host,
        query,
        point,
        GuiQueryOptions {
            blockers,
        },
    )
    .map_err(|_| GuiInputError::StaleContext)?;
    match result.outcome {
        // An open light or modal overlay takes the press from what lies
        // beneath and selects no control.
        GuiQueryOutcome::Hit(hit) if hit.hit.kind == CanvasHitKind::Overlay => Ok(Located::Panel),
        GuiQueryOutcome::Hit(hit) => {
            let publication = host
                .publication(hit.publication)
                .ok_or(GuiInputError::StalePath)?;
            let gui = publication
                .chunk(CanvasSystem::ID)
                .and_then(|chunk| chunk.data::<GuiCanvasPublication>())
                .and_then(|gui| gui.views.get(&hit.output));
            let control = gui.and_then(|gui| {
                hit.hit.ancestry.iter().rev().find_map(|entity| {
                    gui.controls.iter().find(|control| {
                        control.record.target.entity == *entity
                            && control.available
                            && control.hit.eligible
                    })
                })
            });
            Ok(match control {
                Some(control) => Located::Target(Target {
                    control: control.clone(),
                    path: hit.path.iter().map(|step| step.token.clone()).collect(),
                    surface_lifetimes: surface_lifetimes(
                        host,
                        result.view.publication,
                        &hit.path
                            .iter()
                            .map(|step| step.token.clone())
                            .collect::<Vec<_>>(),
                    )?,
                    source: result.view.publication,
                    part: hit.hit.kind.clone(),
                    focus_part: None,
                    step: None,
                }),
                // An ineligible control on a panel is still panel content.
                None if hit.path.iter().any(|step| step.distance.is_some()) => Located::Panel,
                None => Located::Miss,
            })
        }
        GuiQueryOutcome::Miss => Ok(Located::Miss),
        GuiQueryOutcome::Blocked {
            reason: GuiQueryBlockReason::Panel,
            ..
        } => Ok(Located::Panel),
        GuiQueryOutcome::Blocked {
            reason: GuiQueryBlockReason::PickingGeometry,
            ..
        } => Ok(Located::Miss),
        GuiQueryOutcome::Blocked {
            ..
        }
        | GuiQueryOutcome::Unavailable(_) => Err(GuiInputError::Unavailable),
    }
}

pub(in super::super) fn local_point(
    host: &HostRuntime,
    query: ViewQueryTarget,
    target: &Target,
    point: [f32; 2],
) -> Result<[f32; 2], GuiInputError> {
    let hit = &target.control.hit;
    // Captured input keeps projecting onto the plane of the captured target's layer.
    let projected = project_composed_point(host, query, &target.path, point, true, hit.layer)
        .map_err(|_| GuiInputError::StalePath)?
        .ok_or(GuiInputError::Unavailable)?;
    let point = hit.drawing_point(projected.point);
    Ok(std::array::from_fn(|axis| {
        (point[axis] - hit.position[axis]) / hit.scale[axis]
    }))
}
