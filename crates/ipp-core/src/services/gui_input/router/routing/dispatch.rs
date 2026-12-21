//! Validate the completed view, apply common gates, then dispatch by input kind.

use super::queries::{picking_blocked, refresh};
use super::{GuiInputRouter, GuiRoutingContext};
use crate::services::gui_input::GuiInputError;
use crate::services::gui_input::query::{GuiQueryOptions, GuiQueryOutcome, query_composed_input};
use crate::services::gui_input::router::{
    GuiPhysicalButton, GuiPhysicalInput, GuiPhysicalKey, GuiRoutingDelivery, GuiRoutingDisposition,
};
use crate::{HostRuntime, ViewDescriptor, ViewQueryTarget};

impl GuiInputRouter {
    /// Route in ingress order against the supplied completed physical source.
    /// All local changes remain ordinary next-boundary System commands.
    pub fn route(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        view: ViewDescriptor,
        input: GuiPhysicalInput,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<GuiRoutingDisposition, GuiInputError> {
        // A native edit for a control that no longer holds focus is stale: it is
        // rejected without disturbing the current focus, native focus or pointers.
        if let GuiPhysicalInput::Text {
            fence,
            ..
        }
        | GuiPhysicalInput::Client {
            fence,
            ..
        } = &input
            && context
                .focus
                .as_ref()
                .is_none_or(|focus| focus.control.record.target != fence.target)
        {
            return Err(GuiInputError::Unavailable);
        }
        if let GuiPhysicalInput::Client {
            fence,
            ..
        } = &input
            && !self.with_native_text(host, context, |state| {
                state.is_some_and(|state| state.client_input && state.fence == *fence)
            })
        {
            return Err(GuiInputError::Unavailable);
        }
        let result = self.route_inner(host, context, view, input, delivery);
        if result.is_err() {
            for active in context.pointers.values() {
                self.service.cancel_pointer_lease(&active.lease)?;
            }
            context.focus = None;
            context.active = None;
            let _ = self.service.set_native_focus(&context.context, None);
        }
        result
    }

    pub(super) fn route_inner(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        view: ViewDescriptor,
        input: GuiPhysicalInput,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<GuiRoutingDisposition, GuiInputError> {
        context.scroll = None;
        self.admission(host, context, view, &input)?;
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

        // A press of any button outside an open light overlay closes it and
        // is swallowed, wherever it lands.
        if let GuiPhysicalInput::PointerDown {
            point,
            ..
        } = &input
            && self.dismiss_outside(host, context, view, query, *point)?
        {
            return Ok(GuiRoutingDisposition::Blocked);
        }
        if picking_blocked(host, query, &input, context)? {
            return Ok(GuiRoutingDisposition::Blocked);
        }

        if let Some(result) = self.client_pointer(host, context, view, query, &input, delivery)? {
            return Ok(result);
        }

        // A secondary press is a context request, routed below; other presses
        // and releases of non-primary buttons only report what they hit.
        if let GuiPhysicalInput::PointerDown {
            point,
            button,
            ..
        }
        | GuiPhysicalInput::PointerUp {
            point,
            button,
            ..
        } = &input
            && *button != GuiPhysicalButton::Primary
            && !matches!(
                input,
                GuiPhysicalInput::PointerDown {
                    button: GuiPhysicalButton::Secondary,
                    ..
                }
            )
        {
            let result = query_composed_input(
                host,
                query,
                *point,
                GuiQueryOptions {
                    blockers: &context.blockers,
                },
            )
            .map_err(|_| GuiInputError::StaleContext)?;
            return match result.outcome {
                GuiQueryOutcome::Miss => Ok(GuiRoutingDisposition::Miss),
                GuiQueryOutcome::Hit(_)
                | GuiQueryOutcome::Blocked {
                    ..
                } => Ok(GuiRoutingDisposition::Blocked),
                GuiQueryOutcome::Unavailable(_) => Err(GuiInputError::Unavailable),
            };
        }
        for active in context.pointers.values_mut() {
            active.target = refresh(host, view, &active.target)?;
        }
        if let Some(focus) = &mut context.focus {
            *focus = refresh(host, view, focus)?;
        }
        match input {
            GuiPhysicalInput::Client {
                fence,
                event,
            } => self.route_client(host, context, view, fence, event, delivery),
            GuiPhysicalInput::Text {
                fence,
                edit,
            } => self.route_text(host, context, view, fence, edit, delivery),
            GuiPhysicalInput::PointerDown {
                point,
                button: GuiPhysicalButton::Secondary,
                ..
            } => self.pointer_context(host, context, query, point, delivery),
            GuiPhysicalInput::PointerDown {
                pointer,
                point,
                ..
            } => self.pointer_down(host, context, query, pointer, point, delivery),
            GuiPhysicalInput::PointerMove {
                pointer,
                point,
            } => self.pointer_move(host, context, view, query, pointer, point, delivery),
            GuiPhysicalInput::PointerUp {
                pointer,
                point,
                ..
            } => self.pointer_up(host, context, query, pointer, point, delivery),
            GuiPhysicalInput::PointerCancel {
                pointer,
            } => {
                self.cancel_pointer(host, context, pointer, delivery)?;
                Ok(GuiRoutingDisposition::Unhandled)
            }
            GuiPhysicalInput::Blur => self.route_blur(host, context, delivery),
            GuiPhysicalInput::Key {
                key: GuiPhysicalKey::Escape,
                ..
            } => self.route_escape(host, context, view, delivery),
            GuiPhysicalInput::Key {
                key,
                shift,
            } => self.route_key(host, context, view, key, shift, delivery),
            GuiPhysicalInput::Wheel {
                point,
                delta,
                shift,
            } => self.route_wheel(host, context, query, point, delta, shift, delivery),
        }
    }
}
