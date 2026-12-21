//! Build and enqueue local commands with a reserved delivery permit.

use super::{GuiInputRouter, GuiRoutingContext, Target};
use crate::HostRuntime;
use crate::services::gui_input::router::GuiRoutingDelivery;
use crate::services::gui_input::{
    GuiDeliveryError, GuiDeliveryPermit, GuiDeliveryTerminal, GuiInputCommand, GuiInputError,
};
use crate::systems::gui::GuiSystem;
use crate::systems::gui::local::{GuiEntityTarget, GuiLocalAction, GuiLocalCommand};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

impl GuiInputRouter {
    pub(in super::super) fn input(
        &mut self,
        host: &HostRuntime,
        context: &mut GuiRoutingContext,
        target: &Target,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<GuiInputCommand, GuiInputError> {
        self.next_request = self
            .next_request
            .checked_add(1)
            .ok_or(GuiInputError::Capacity)?;
        let permit = delivery.command()?;
        let identity = target.control.record.target;
        *context
            .queued_worlds
            .borrow_mut()
            .entry(identity.world)
            .or_default() += 1;
        let permit: Box<dyn GuiDeliveryPermit> = Box::new(DispatchPermit {
            inner: Some(permit),
            worlds: context.queued_worlds.clone(),
            world: identity.world,
        });
        self.service
            .reserve_routed_source(
                host,
                &context.context,
                identity,
                self.next_request,
                &target.path,
                Some(target.source),
                permit,
            )
            .map_err(|error| {
                let (reason, permit) = error.into_parts();
                permit.settle(GuiDeliveryTerminal::Rejected(reason));
                reason
            })
    }

    pub(in super::super) fn action(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        target: &Target,
        action: GuiLocalAction,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<(), GuiInputError> {
        let input = self.input(host, context, target, delivery)?;
        enqueue(
            host,
            context.queue_owner,
            target.control.record.target,
            GuiLocalCommand::routed(input, action)?,
        )
    }

    pub(super) fn request_context(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        target: &Target,
        point: [f32; 2],
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<(), GuiInputError> {
        let input = self.input(host, context, target, delivery)?;
        enqueue(
            host,
            context.queue_owner,
            target.control.record.target,
            GuiLocalCommand::context(input, point)?,
        )
    }
}

pub(in super::super) fn enqueue(
    host: &mut HostRuntime,
    owner: u64,
    target: GuiEntityTarget,
    command: GuiLocalCommand,
) -> Result<(), GuiInputError> {
    host.world_mut(target.world.id())
        .ok_or(GuiInputError::Unavailable)?
        .enqueue_system_command(GuiSystem::ID, owner, command)
        .map_err(|_| GuiInputError::Unavailable)
}

struct DispatchPermit {
    inner: Option<Box<dyn GuiDeliveryPermit>>,
    worlds: Rc<RefCell<BTreeMap<crate::WorldRef, usize>>>,
    world: crate::WorldRef,
}

impl GuiDeliveryPermit for DispatchPermit {
    fn prepare_native(
        &mut self,
        state: &crate::systems::gui::local::GuiNativeTextState,
    ) -> Result<(), GuiDeliveryError> {
        self.inner
            .as_mut()
            .expect("live dispatch permit")
            .prepare_native(state)
    }

    fn prepare(
        &mut self,
        effect: Option<&crate::systems::gui::local::GuiLocalEffect>,
    ) -> Result<(), GuiDeliveryError> {
        self.inner
            .as_mut()
            .expect("live dispatch permit")
            .prepare(effect)
    }

    fn settle(mut self: Box<Self>, terminal: GuiDeliveryTerminal) {
        self.inner
            .take()
            .expect("unsettled dispatch permit")
            .settle(terminal);
    }
}

impl Drop for DispatchPermit {
    fn drop(&mut self) {
        let mut worlds = self.worlds.borrow_mut();
        let count = worlds.get_mut(&self.world).expect("pending dispatch World");
        *count -= 1;
        if *count == 0 {
            worlds.remove(&self.world);
        }
    }
}
