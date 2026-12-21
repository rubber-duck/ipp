//! Context lifecycle, physical ownership and receipt admission.

use super::delivery::enqueue;
use super::queries::{current_target, hit, live, picking_blocked, refresh};
use super::{GuiInputRouter, GuiRoutingContext, Target};
use crate::services::gui_input::query::GuiPickingBlocker;
use crate::services::gui_input::router::{
    GuiPhysicalInput, GuiRoutingCancellation, GuiRoutingDelivery,
};
use crate::services::gui_input::{GuiInputError, GuiNativeCancellation};
use crate::systems::gui::local::{GuiLocalCommand, GuiScrollChain};
use crate::{HostRuntime, ViewDescriptor, ViewQueryTarget};
use std::collections::BTreeMap;
use std::rc::Rc;

impl GuiInputRouter {
    /// Cancel stale physical ownership after the Host frame, including idle
    /// input, and make logical focus a client command set in a presented World
    /// this context's keyboard target. Completed policy plus the current
    /// scheduling domain determine eligibility; adopting focus queues ordinary
    /// routed commands, and no extra World evaluation occurs here.
    pub fn synchronize(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        view: Option<ViewDescriptor>,
    ) -> GuiRoutingCancellation {
        let mut cancelled = GuiRoutingCancellation::default();
        context.pointers.retain(|pointer, active| {
            if view.is_some_and(|view| current_target(host, view, &active.target).is_ok())
                && active.lease.usable()
            {
                return true;
            }
            let _ = self.service.cancel_pointer_lease(&active.lease);
            let _ = self
                .service
                .set_pointer_capture(&context.context, *pointer, None);
            cancelled.pointers[cancelled.count] = *pointer;
            cancelled.count += 1;
            false
        });
        if let Some(focus) = &context.focus {
            let result = view
                .ok_or(GuiInputError::Unavailable)
                .and_then(|view| current_target(host, view, focus));
            if let Some(view) = view.filter(|_| result.is_ok()) {
                context.focus = refresh(host, view, focus).ok();
            } else {
                cancelled.focus = context.context.0.native.borrow().focus.is_some();
                let _ = self.service.set_native_focus(&context.context, None);
                context.focus = None;
            }
        }
        if let Some(view) = view
            && self.follow_logical_focus(host, context, view).is_err()
        {
            context.focus = None;
        }
        if context.focus.is_none() && context.context.0.native.borrow().focus.is_some() {
            cancelled.focus = true;
            let _ = self.service.set_native_focus(&context.context, None);
        }

        // Once its World settled this context's work, the publication names
        // the active item.
        if context.active.as_ref().is_some_and(|active| {
            !context
                .queued_worlds
                .borrow()
                .contains_key(&active.control.record.target.world)
        }) {
            context.active = None;
        }
        cancelled
    }

    /// Acquire a fresh context. The caller first validates its physical selection.
    pub fn bind(
        &self,
        host: &HostRuntime,
        root: crate::WorldRef,
        queue_owner: u64,
        blockers: Vec<GuiPickingBlocker>,
    ) -> Result<(GuiRoutingContext, Vec<GuiNativeCancellation>), GuiInputError> {
        let session = self.service.open_session()?;
        let binding = match self.service.bind_context(host, &session, root) {
            Ok(binding) => binding,
            Err(error) => {
                self.service.close_session(&session);
                return Err(error);
            }
        };
        Ok((
            GuiRoutingContext {
                session,
                context: binding.context,
                pointers: BTreeMap::new(),
                focus: None,
                active: None,
                number_edit: false,
                scroll: None,
                blockers,
                queue_owner,
                queued_worlds: Rc::default(),
            },
            binding.cancelled,
        ))
    }

    /// Revoke before physical selection, context or viewport replacement.
    pub fn release(
        &self,
        host: &mut HostRuntime,
        context: GuiRoutingContext,
    ) -> Vec<GuiNativeCancellation> {
        let worlds: Vec<_> = context.queued_worlds.borrow().keys().copied().collect();
        let mut cancelled = self.service.release_context(&context.context);
        cancelled.extend(self.service.close_session(&context.session));
        for world in worlds {
            if host.world_ref(world.id()) == Some(world)
                && let Some(mut world) = host.world_mut(world.id())
            {
                world.release_system_session(context.queue_owner);
            }
        }
        cancelled
    }

    /// A receipt-local wheel remainder, read only after every child command settles.
    pub fn scroll_remainder(&self, context: &GuiRoutingContext) -> Option<GuiScrollChain> {
        context.scroll.clone()
    }

    /// Negative admission at receipt, before an older gate can close. This does
    /// not route positive work ahead of the Host-owned publication boundary.
    pub fn admission(
        &self,
        host: &HostRuntime,
        context: &GuiRoutingContext,
        view: ViewDescriptor,
        input: &GuiPhysicalInput,
    ) -> Result<(), GuiInputError> {
        self.service.context(&context.context)?;
        if context.context.root().output != view.output
            || context.context.root().viewport != view.viewport
        {
            return Err(GuiInputError::StaleContext);
        }
        let query = ViewQueryTarget::BoundView {
            binding: context.context.root(),
            publication: Some(view.publication),
        };
        host.resolve_view(query)
            .map_err(|_| GuiInputError::StaleContext)?;
        if matches!(
            input,
            GuiPhysicalInput::PointerCancel { .. } | GuiPhysicalInput::Blur
        ) {
            return Ok(());
        }
        live(host, view.output.world())?;
        if picking_blocked(host, query, input, context)? {
            return Ok(());
        }
        let target = match input {
            GuiPhysicalInput::PointerDown {
                point,
                ..
            }
            | GuiPhysicalInput::Wheel {
                point,
                ..
            } => hit(host, query, *point, &context.blockers)?,
            GuiPhysicalInput::PointerMove {
                pointer,
                point,
            }
            | GuiPhysicalInput::PointerUp {
                pointer,
                point,
                ..
            } => match context.pointers.get(pointer) {
                Some(pointer) if pointer.pressed => Some(refresh(host, view, &pointer.target)?),
                _ => hit(host, query, *point, &context.blockers)?,
            },
            GuiPhysicalInput::Client {
                ..
            }
            | GuiPhysicalInput::Text {
                ..
            }
            | GuiPhysicalInput::Key {
                ..
            } => context
                .focus
                .as_ref()
                .map(|focus| refresh(host, view, focus))
                .transpose()?,
            _ => None,
        };
        if let Some(target) = target {
            live(host, target.control.record.target.world)?;
            for edge in target.path {
                live(host, edge.parent())?;
            }
        }
        Ok(())
    }

    pub(in super::super) fn focus(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        target: Target,
        visible: bool,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<(), GuiInputError> {
        if context
            .focus
            .as_ref()
            .is_some_and(|focus| focus.control.record.target != target.control.record.target)
        {
            let previous = context.focus.take().expect("previous focus");
            self.blur(host, context, &previous, delivery)?;
        }
        let input = self.input(host, context, &target, delivery)?;
        enqueue(
            host,
            context.queue_owner,
            target.control.record.target,
            GuiLocalCommand::focus(input, target.focus_part(), visible)?,
        )?;
        context.focus = Some(target);
        self.service.set_native_focus(
            &context.context,
            context
                .focus
                .as_ref()
                .map(|focus| focus.control.record.target),
        )?;
        Ok(())
    }
}
