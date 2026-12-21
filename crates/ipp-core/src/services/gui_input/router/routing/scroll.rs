//! Wheel dispatch and scroll-chain selection across nested attachments.

use super::delivery::enqueue;
use super::queries::{hit, local_point, surface_lifetimes};
use super::{GuiInputRouter, GuiRoutingContext, RoutingResult, Target};
use crate::services::gui_input::GuiInputError;
use crate::services::gui_input::query::{
    GuiPickingBlocker, GuiQueryBlockReason, GuiQueryOptions, GuiQueryOutcome, query_composed_input,
};
use crate::services::gui_input::router::value_controls::{color_rail_channel, wheel_steps};
use crate::services::gui_input::router::{
    GuiRoutingDelivery, GuiRoutingDisposition, GuiRoutingHit,
};
use crate::systems::canvas::{CanvasHitKind, CanvasSystem};
use crate::systems::gui::local::{GuiClientInput, GuiControlKind, GuiLocalCommand, GuiScrollChain};
use crate::systems::gui::presentation::GuiCanvasPublication;
use crate::{HostRuntime, ViewQueryTarget, WorldAttachmentToken, WorldPublicationId};

impl GuiInputRouter {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn route_wheel(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        query: ViewQueryTarget,
        point: [f32; 2],
        delta: [f32; 2],
        shift: bool,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> RoutingResult {
        let over = hit(host, query, point, &context.blockers)?;
        if let Some(target) = &over {
            delivery.wheel_hit(GuiRoutingHit {
                target: target.control.record.target,
                path: &target.path,
            })?;
        }
        if let Some(target) = over
            .as_ref()
            .filter(|target| target.control.record.kind == GuiControlKind::InputTarget)
        {
            let local = local_point(host, query, target, point)?;
            self.emit_client_input(
                host,
                context,
                target,
                None,
                GuiClientInput::Wheel {
                    point: local,
                    delta,
                },
                delivery,
            )?;
            return Ok(GuiRoutingDisposition::Routed {
                target: target.control.record.target,
            });
        }
        // Sliders and dials take wheel input at the pointer without
        // moving keyboard focus. A range chooses its pointed/nearest
        // thumb, independently of the thumb keyboard focus names.
        if let Some(target) = over
            .clone()
            .filter(|target| target.control.slider.is_some())
            && let Some(steps) = wheel_steps(delta)
        {
            let target = self.pointed_part(host, context, query, target, point, true)?;
            self.step_value(host, context, &target, steps, shift, delivery)?;
            return Ok(GuiRoutingDisposition::Routed {
                target: target.control.record.target,
            });
        }
        // Other value controls retain focus-gated wheel handling:
        // numeric fields and only a colour control's focused rail.
        if let Some(focus) = context
            .focus
            .clone()
            .filter(|focus| focus.control.color.is_some() && focus.focus_part() > 0)
            && let Some(steps) = wheel_steps(delta)
            && let Some(over) = over.clone()
            && over.control.record.target == focus.control.record.target
            && over.path == focus.path
            && self
                .pointed_part(host, context, query, over, point, false)
                .ok()
                .and_then(|over| over.focus_part)
                == Some(focus.focus_part())
        {
            let channel = color_rail_channel(focus.focus_part());
            self.color_step(host, context, &focus, channel, steps, shift, delivery)?;
            return Ok(GuiRoutingDisposition::Routed {
                target: focus.control.record.target,
            });
        }
        if let Some(focus) = context
            .focus
            .clone()
            .filter(|focus| focus.control.steps_value())
            && let Some(steps) = wheel_steps(delta)
            && over.as_ref().is_some_and(|target| {
                target.control.record.target == focus.control.record.target
                    && target.path == focus.path
            })
        {
            self.step_value(host, context, &focus, steps, shift, delivery)?;
            return Ok(GuiRoutingDisposition::Routed {
                target: focus.control.record.target,
            });
        }
        let targets = scroll_targets(host, query, point, &context.blockers)?;
        let Some(first) = targets.first() else {
            return Ok(GuiRoutingDisposition::Unhandled);
        };
        let identity = first.control.record.target;
        self.scroll(host, context, &targets, delta, None, delivery)?;
        Ok(GuiRoutingDisposition::Routed {
            target: identity,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn scroll(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        targets: &[Target],
        delta: [f32; 2],
        scrolling: Option<u64>,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<(), GuiInputError> {
        let chain = GuiScrollChain::new(delta)?;
        let mut prepared = Vec::new();
        for target in targets {
            let input = self.input(host, context, target, delivery)?;
            let command = GuiLocalCommand::scroll(input, chain.clone())?;
            prepared
                .try_reserve_exact(1)
                .map_err(|_| GuiInputError::Capacity)?;
            prepared.push(command);
        }
        for (target, command) in targets.iter().zip(prepared) {
            enqueue(
                host,
                context.queue_owner,
                target.control.record.target,
                command,
            )?;
        }
        chain.seal();
        context.scroll = Some(chain);
        self.disarm_scrolled_taps(host, context, targets, delta, scrolling, delivery)
    }

    /// A scroll that moves content disarms the held button and checkbox taps of
    /// every panel in its chain, so their releases activate nothing. Slider and
    /// text presses own their drags and survive, as does the scrolling pointer.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn disarm_scrolled_taps(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        targets: &[Target],
        delta: [f32; 2],
        scrolling: Option<u64>,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<(), GuiInputError> {
        if !targets.iter().any(|target| scroll_moves(target, delta)) {
            return Ok(());
        }
        let held: Vec<u64> = context
            .pointers
            .iter()
            .filter(|(pointer, active)| {
                Some(**pointer) != scrolling
                    && active.pressed
                    && active.tap
                    && matches!(
                        active.target.control.record.kind,
                        GuiControlKind::Button | GuiControlKind::Checkbox
                    )
                    && targets.iter().any(|target| {
                        target.control.record.target.world
                            == active.target.control.record.target.world
                            && target.path == active.target.path
                    })
            })
            .map(|(pointer, _)| *pointer)
            .collect();
        for pointer in held {
            let mut active = context.pointers[&pointer].clone();
            self.disarm_tap(host, context, pointer, &mut active, delivery)?;
            context.pointers.insert(pointer, active);
        }
        Ok(())
    }
}

pub(super) fn scroll_targets(
    host: &HostRuntime,
    query: ViewQueryTarget,
    point: [f32; 2],
    blockers: &[GuiPickingBlocker],
) -> Result<Vec<Target>, GuiInputError> {
    let result = query_composed_input(
        host,
        query,
        point,
        GuiQueryOptions {
            blockers,
        },
    )
    .map_err(|_| GuiInputError::StaleContext)?;
    let hit = match result.outcome {
        GuiQueryOutcome::Hit(hit) => hit,
        // Panel content without a scroll target leaves the wheel unconsumed.
        GuiQueryOutcome::Miss
        | GuiQueryOutcome::Blocked {
            reason: GuiQueryBlockReason::Panel,
            ..
        } => return Ok(Vec::new()),
        _ => return Err(GuiInputError::Unavailable),
    };
    let mut targets = Vec::new();
    let mut path: Vec<_> = hit.path.iter().map(|step| step.token.clone()).collect();
    if append_scroll_targets(
        host,
        hit.publication,
        hit.output,
        &hit.hit.ancestry,
        &path,
        result.view.publication,
        &mut targets,
    ) {
        return Ok(targets);
    }
    for step in hit.path.iter().rev() {
        path.pop();
        let publication = host
            .publication(step.publication)
            .ok_or(GuiInputError::StalePath)?;
        let edge = publication
            .attachments
            .iter()
            .find(|edge| edge.token == step.token)
            .ok_or(GuiInputError::StalePath)?;
        if let Some(output) = edge.placement_output
            && let Some(canvas) = publication.output(output).and_then(|chunk| chunk.data::<crate::systems::canvas::CanvasPublication>())
            && let Some(anchor) = canvas.hits.iter().find(|hit| matches!(&hit.kind, CanvasHitKind::Attachment { token, .. } if *token == edge.token))
            && append_scroll_targets(host, publication.id, output, &anchor.ancestry, &path, result.view.publication, &mut targets) {
            break;
        }
    }
    Ok(targets)
}

/// Append the scroll views and virtual lists of `ancestry`, innermost first,
/// up to the first open overlay: the wheel's scroll chain ends at an overlay.
/// Returns whether it reached one.
#[allow(clippy::too_many_arguments)]
fn append_scroll_targets(
    host: &HostRuntime,
    source: WorldPublicationId,
    output: crate::OutputRef,
    ancestry: &[crate::EntityId],
    path: &[WorldAttachmentToken],
    root: WorldPublicationId,
    targets: &mut Vec<Target>,
) -> bool {
    let Ok(lifetimes) = surface_lifetimes(host, root, path) else {
        return false;
    };
    let Some(gui) = host
        .publication(source)
        .and_then(|publication| publication.chunk(CanvasSystem::ID))
        .and_then(|chunk| chunk.data::<GuiCanvasPublication>())
        .and_then(|gui| gui.views.get(&output))
    else {
        return false;
    };
    for entity in ancestry.iter().rev() {
        if let Some(control) = gui.controls.iter().find(|control| {
            control.record.target.entity == *entity
                && control.hit.eligible
                && control.available
                && matches!(
                    control.record.kind,
                    GuiControlKind::ScrollView | GuiControlKind::VirtualList
                )
        }) {
            targets.push(Target {
                control: control.clone(),
                path: path.to_vec(),
                surface_lifetimes: lifetimes.clone(),
                source: root,
                part: CanvasHitKind::Entity,
                focus_part: None,
                step: None,
            });
        }
        if gui
            .overlays
            .iter()
            .any(|overlay| overlay.target.entity == *entity)
        {
            return true;
        }
    }
    false
}

pub(super) fn scroll_offset(target: &Target) -> [f32; 2] {
    target
        .control
        .record
        .scroll()
        .map_or([0.0; 2], |(offset, _)| offset)
}

/// Whether the completed scroll state leaves room to move along `delta`.
fn scroll_moves(target: &Target, delta: [f32; 2]) -> bool {
    let Some((offset, capacity)) = target.control.record.scroll() else {
        return false;
    };
    (0..2).any(|axis| {
        (delta[axis] > 0.0 && offset[axis] < capacity[axis])
            || (delta[axis] < 0.0 && offset[axis] > 0.0)
    })
}
