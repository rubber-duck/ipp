//! Keyboard focus traversal, control actions and overlay dismissal.

use super::delivery::enqueue;
use super::{GuiInputRouter, GuiRoutingContext, RoutingResult};
use crate::services::gui_input::GuiInputError;
use crate::services::gui_input::router::{
    GuiPhysicalInput, GuiPhysicalKey, GuiRoutingDelivery, GuiRoutingDisposition, group, keyboard,
    overlay,
};
use crate::systems::gui::local::{GuiControlKind, GuiLocalAction, GuiLocalCommand, GuiTextEdit};
use crate::{HostRuntime, ViewDescriptor};

impl GuiInputRouter {
    // Escape first discards a pending numeric edit, then closes the
    // topmost dismissible overlay, and only then blurs.
    pub(super) fn route_escape(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        view: ViewDescriptor,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> RoutingResult {
        if let Some(focus) = context.focus.clone()
            && self.number_edit_pending(host, context, &focus)
        {
            self.focus(host, context, focus.clone(), true, delivery)?;
            let input = self.input(host, context, &focus, delivery)?;
            enqueue(
                host,
                context.queue_owner,
                focus.control.record.target,
                GuiLocalCommand::number_discard(input)?,
            )?;
            context.number_edit = false;
            return Ok(GuiRoutingDisposition::Routed {
                target: focus.control.record.target,
            });
        }
        if let Some(disposition) = self.escape_overlay(host, context, view, delivery)? {
            return Ok(disposition);
        }
        self.route_blur(host, context, delivery)
    }

    pub(super) fn route_blur(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> RoutingResult {
        while let Some(pointer) = context.pointers.keys().next().copied() {
            self.cancel_pointer(host, context, pointer, delivery)?;
        }
        if let Some(focus) = context.focus.take() {
            self.blur(host, context, &focus, delivery)?;
        }
        self.service.set_native_focus(&context.context, None)?;
        Ok(GuiRoutingDisposition::Unhandled)
    }

    pub(super) fn route_key(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        view: ViewDescriptor,
        key: GuiPhysicalKey,
        shift: bool,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> RoutingResult {
        let key = match key {
            GuiPhysicalKey::Tab if shift => GuiPhysicalKey::BackTab,
            key => key,
        };
        if matches!(key, GuiPhysicalKey::Tab | GuiPhysicalKey::BackTab) {
            let candidates = group::tab_stops(
                keyboard::targets(host, view, context.focus.as_ref())?,
                context.focus.as_ref(),
            );
            if candidates.is_empty() {
                return Ok(GuiRoutingDisposition::Unhandled);
            }
            let current = context.focus.as_ref().and_then(|focus| {
                candidates
                    .iter()
                    .position(|candidate| candidate.same_stop(focus))
            });
            let index = match (current, key) {
                (Some(index), GuiPhysicalKey::BackTab) => {
                    (index + candidates.len() - 1) % candidates.len()
                }
                (Some(index), _) => (index + 1) % candidates.len(),
                (None, GuiPhysicalKey::BackTab) => {
                    candidates
                        .iter()
                        .take_while(|candidate| candidate.path == candidates[0].path)
                        .count()
                        - 1
                }
                (None, _) => 0,
            };
            let target = candidates[index].clone();
            let identity = target.control.record.target;
            self.focus(host, context, target, true, delivery)?;
            return Ok(GuiRoutingDisposition::Routed {
                target: identity,
            });
        }
        let Some(target) = context.focus.clone() else {
            return Ok(GuiRoutingDisposition::Unhandled);
        };

        // An open modal overlay blocks keys to what lies under it.
        if overlay::under_modal(host, view, &target)? {
            return Ok(GuiRoutingDisposition::Blocked);
        }
        self.focus(host, context, target.clone(), true, delivery)?;
        // The Menu key and Shift+F10 request a context at the
        // bottom-left corner of the focused control's visible box.
        if key == GuiPhysicalKey::ContextMenu || (key == GuiPhysicalKey::F10 && shift) {
            let hit = &target.control.hit;
            let corner = [
                hit.bounds[0].max(hit.clip[0]),
                hit.bounds[3].min(hit.clip[3]),
            ];
            let corner = hit
                .space
                .as_ref()
                .map_or(corner, |s| s.affine.point(corner));
            self.request_context(host, context, &target, corner, delivery)?;
            return Ok(GuiRoutingDisposition::Routed {
                target: target.control.record.target,
            });
        }
        if let Some(disposition) = self.group_key(host, context, view, &target, key, delivery)? {
            return Ok(disposition);
        }
        if target.control.record.kind == GuiControlKind::TextInput
            && let Some((fence, edit)) = self.with_native_text(host, context, |state| {
                let state = state.filter(|state| state.multiline && state.composition.is_none())?;
                let edit = match key {
                    GuiPhysicalKey::Enter => GuiTextEdit::Insert("\n".into()),
                    GuiPhysicalKey::Left => GuiTextEdit::Navigate {
                        direction: 4,
                        extend: shift,
                    },
                    GuiPhysicalKey::Right => GuiTextEdit::Navigate {
                        direction: 5,
                        extend: shift,
                    },
                    GuiPhysicalKey::Up => GuiTextEdit::Navigate {
                        direction: 0,
                        extend: shift,
                    },
                    GuiPhysicalKey::Down => GuiTextEdit::Navigate {
                        direction: 1,
                        extend: shift,
                    },
                    GuiPhysicalKey::Home => GuiTextEdit::Navigate {
                        direction: 2,
                        extend: shift,
                    },
                    GuiPhysicalKey::End => GuiTextEdit::Navigate {
                        direction: 3,
                        extend: shift,
                    },
                    _ => return None,
                };
                Some((state.fence, edit))
            })
        {
            return self.route_inner(
                host,
                context,
                view,
                GuiPhysicalInput::Text {
                    fence,
                    edit,
                },
                delivery,
            );
        }
        // Up and Down step a numeric text input, by the fine step
        // with Shift, after committing its edit; Left and Right stay
        // with its text.
        if target.control.number.is_some()
            && let Some(steps) = match key {
                GuiPhysicalKey::Down => Some(-1.0),
                GuiPhysicalKey::Up => Some(1.0),
                _ => None,
            }
        {
            let input = self.input(host, context, &target, delivery)?;
            enqueue(
                host,
                context.queue_owner,
                target.control.record.target,
                GuiLocalCommand::number_step(input, steps, shift)?,
            )?;
            return Ok(GuiRoutingDisposition::Routed {
                target: target.control.record.target,
            });
        }
        if target.control.color.is_some()
            && let Some(disposition) =
                self.color_key(host, context, &target, key, shift, delivery)?
        {
            return Ok(disposition);
        }
        // In either orientation, Right and Up increase a value and
        // Left and Down decrease it, by the fine step with Shift.
        if target.control.steps_value()
            && let Some(steps) = match key {
                GuiPhysicalKey::Left | GuiPhysicalKey::Down => Some(-1.0),
                GuiPhysicalKey::Right | GuiPhysicalKey::Up => Some(1.0),
                _ => None,
            }
        {
            self.step_value(host, context, &target, steps, shift, delivery)?;
            return Ok(GuiRoutingDisposition::Routed {
                target: target.control.record.target,
            });
        }
        // Home and End move the focused thumb to its legal bound: the
        // range's end, or a range's other thumb.
        if target.control.record.kind == GuiControlKind::Slider
            && matches!(key, GuiPhysicalKey::Home | GuiPhysicalKey::End)
        {
            let slider = target.control.slider.ok_or(GuiInputError::Unavailable)?;
            let bound = if key == GuiPhysicalKey::Home {
                slider.min
            } else {
                slider.max
            };
            self.move_thumb(host, context, &target, bound, delivery)?;
            return Ok(GuiRoutingDisposition::Routed {
                target: target.control.record.target,
            });
        }
        let action = match (key, target.control.record.kind) {
            (GuiPhysicalKey::Enter | GuiPhysicalKey::Space, GuiControlKind::Button) => {
                GuiLocalAction::Press
            }
            (GuiPhysicalKey::Space, GuiControlKind::Checkbox) => GuiLocalAction::Toggle,
            (GuiPhysicalKey::Enter, GuiControlKind::TextInput) => GuiLocalAction::Submit,
            _ => return Ok(GuiRoutingDisposition::Unhandled),
        };
        self.action(host, context, &target, action, delivery)?;
        Ok(GuiRoutingDisposition::Routed {
            target: target.control.record.target,
        })
    }
}
