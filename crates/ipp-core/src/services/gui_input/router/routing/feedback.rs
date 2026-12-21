//! Pointer leases, hover feedback and cancellation.

use super::delivery::enqueue;
use super::{GuiInputRouter, GuiRoutingContext, Pointer, Target};
use crate::HostRuntime;
use crate::services::gui_input::router::{GuiRoutingDelivery, group};
use crate::services::gui_input::{GUI_INPUT_MAX_POINTERS, GuiInputError, GuiPointerLease};
use crate::systems::canvas::{CanvasAxis, CanvasHitKind};
use crate::systems::gui::local::{GuiInteractionPart, GuiInteractionUpdate, GuiLocalCommand};

impl GuiInputRouter {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn feedback(
        &mut self,
        host: &HostRuntime,
        context: &mut GuiRoutingContext,
        target: &Target,
        pointer: u64,
        lease: Option<GuiPointerLease>,
        update: GuiInteractionUpdate,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<(GuiLocalCommand, GuiPointerLease), GuiInputError> {
        let input = self.input(host, context, target, delivery)?;
        let lease = match lease {
            Some(lease) => lease,
            None => self.service.pointer_lease(&input, pointer)?,
        };
        Ok((
            GuiLocalCommand::part_interaction(
                input,
                lease.clone(),
                update,
                interaction_part(target),
            )?,
            lease,
        ))
    }

    pub(super) fn cancel_pointer(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        pointer: u64,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<(), GuiInputError> {
        if let Some(active) = context.pointers.remove(&pointer) {
            let result = self.feedback(
                host,
                context,
                &active.target,
                pointer,
                Some(active.lease.clone()),
                GuiInteractionUpdate::Cancel,
                delivery,
            );
            match result {
                Ok((command, _)) => {
                    if let Err(error) = enqueue(
                        host,
                        context.queue_owner,
                        active.target.control.record.target,
                        command,
                    ) {
                        self.service.cancel_pointer_lease(&active.lease)?;
                        return Err(error);
                    }
                }
                Err(error) => {
                    self.service.cancel_pointer_lease(&active.lease)?;
                    return Err(error);
                }
            }
            self.service
                .set_pointer_capture(&context.context, pointer, None)?;
        }
        Ok(())
    }

    pub(super) fn enter_hover(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        pointer: u64,
        target: Target,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<(), GuiInputError> {
        if context.pointers.len() >= GUI_INPUT_MAX_POINTERS {
            return Err(GuiInputError::Capacity);
        }
        let identity = target.control.record.target;
        let (command, lease) = self.feedback(
            host,
            context,
            &target,
            pointer,
            None,
            GuiInteractionUpdate::Hover(true),
            delivery,
        )?;
        group::note_hover(context, &target);
        context.pointers.insert(
            pointer,
            Pointer {
                target,
                lease,
                pressed: false,
                tap: false,
                drag: None,
            },
        );
        enqueue(host, context.queue_owner, identity, command)?;
        Ok(())
    }

    /// End an unpressed pointer's hover before it moves elsewhere. A hover
    /// whose feedback has not been applied yet only revokes its candidate
    /// lease: the queued Hover then fails validation instead of lighting the
    /// old control, so a burst of moves between mutation boundaries queues one
    /// command per move rather than a Hover and a Cancel.
    pub(super) fn leave_hover(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        pointer: u64,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<(), GuiInputError> {
        match context.pointers.get(&pointer) {
            Some(active) if !active.lease.is_live() => {
                let active = context.pointers.remove(&pointer).expect("hovering pointer");
                self.service.cancel_pointer_lease(&active.lease)
            }
            _ => self.cancel_pointer(host, context, pointer, delivery),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn disarm_tap(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        pointer: u64,
        active: &mut Pointer,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<(), GuiInputError> {
        for update in [
            GuiInteractionUpdate::Release,
            GuiInteractionUpdate::Hover(false),
        ] {
            let (command, _) = self.feedback(
                host,
                context,
                &active.target,
                pointer,
                Some(active.lease.clone()),
                update,
                delivery,
            )?;
            enqueue(
                host,
                context.queue_owner,
                active.target.control.record.target,
                command,
            )?;
        }
        active.tap = false;
        Ok(())
    }
}

/// The control part a pointer names for skin feedback: a focus part of a
/// control with several, a numeric input's step part, else the hit part.
pub(super) fn interaction_part(target: &Target) -> GuiInteractionPart {
    if let Some(part) = target.focus_part {
        return GuiInteractionPart::FocusPart(part);
    }
    if let Some(step) = target.step {
        return GuiInteractionPart::Step(step);
    }
    let axis = |axis: &CanvasAxis| usize::from(*axis == CanvasAxis::Vertical);
    match &target.part {
        CanvasHitKind::ScrollTrack {
            axis: bar,
        } => GuiInteractionPart::ScrollTrack(axis(bar)),
        CanvasHitKind::ScrollThumb {
            axis: bar,
        } => GuiInteractionPart::ScrollThumb(axis(bar)),
        _ => GuiInteractionPart::Control,
    }
}
