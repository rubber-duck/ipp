//! Synchronize native text presentation and enqueue fenced edits.

use super::delivery::enqueue;
use super::{GuiInputRouter, GuiRoutingContext, RoutingResult};
use crate::services::gui_input::GuiInputError;
use crate::services::gui_input::router::{
    GuiPhysicalKey, GuiRoutingDelivery, GuiRoutingDisposition, overlay,
};
use crate::systems::gui::local::{GuiLocalCommand, GuiTextEdit, GuiTextFence};
use crate::{HostRuntime, ViewDescriptor};

impl GuiInputRouter {
    /// Read only the exact physical focus owner's authoritative native state.
    pub fn with_native_text<Result>(
        &self,
        host: &mut HostRuntime,
        context: &GuiRoutingContext,
        inspect: impl FnOnce(Option<&crate::systems::gui::local::GuiNativeTextState>) -> Result,
    ) -> Result {
        if context.context.0.native.borrow().focus.is_none() {
            return inspect(None);
        }
        let Some(focus) = context.focus.as_ref() else {
            return inspect(None);
        };
        let Some(world) = host.world_mut(focus.control.record.target.world.id()) else {
            return inspect(None);
        };
        inspect(world.gui_native_text(focus.control.record.target, context.session.id()))
    }

    /// Synchronize platform state with the latest measured caret in Canvas coordinates.
    pub fn with_native_presentation<Result>(
        &self,
        host: &mut HostRuntime,
        context: &GuiRoutingContext,
        inspect: impl FnOnce(Option<&crate::systems::gui::local::GuiNativeTextState>) -> Result,
    ) -> Result {
        if context.context.0.native.borrow().focus.is_none() {
            return inspect(None);
        }
        let Some(focus) = context.focus.as_ref() else {
            return inspect(None);
        };
        let Some(world) = host.world_mut(focus.control.record.target.world.id()) else {
            return inspect(None);
        };
        let state = world
            .gui_native_text(focus.control.record.target, context.session.id())
            .cloned()
            .map(|mut state| {
                state.caret_bounds = focus.control.text.as_ref().and_then(|(layout, origin)| {
                    let caret = state.caret(layout)?;
                    let hit = &focus.control.hit;
                    let x = (origin[0] + caret.position[0] * layout.font_size) * hit.scale[0]
                        + hit.position[0];
                    let y = (origin[1] + caret.position[1] * layout.font_size) * hit.scale[1]
                        + hit.position[1];
                    let bottom = y + caret.height * layout.font_size * hit.scale[1];
                    Some([x, y.min(bottom), 0.0, (bottom - y).abs()])
                });
                state
            });
        inspect(state.as_ref())
    }

    pub(super) fn route_text(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        view: ViewDescriptor,
        fence: GuiTextFence,
        edit: GuiTextEdit,
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> RoutingResult {
        let target = context
            .focus
            .clone()
            .filter(|target| target.control.record.target == fence.target)
            .ok_or(GuiInputError::Unavailable)?;
        if overlay::under_modal(host, view, &target)? {
            return Ok(GuiRoutingDisposition::Blocked);
        }

        let mut upstream = false;
        let edit = if let GuiTextEdit::Navigate {
            direction: direction @ 0..=3,
            extend,
        } = edit
        {
            let native = host
                .world_mut(fence.target.world.id())
                .and_then(|world| {
                    world
                        .gui_native_text(fence.target, context.session.id())
                        .cloned()
                })
                .filter(|state| {
                    state.fence == fence && state.multiline && state.composition.is_none()
                })
                .ok_or(GuiInputError::Unavailable)?;
            let (layout, _) = target
                .control
                .text
                .as_ref()
                .ok_or(GuiInputError::Unavailable)?;
            let [anchor, _] = native.selection;
            let position = native.caret(layout).ok_or(GuiInputError::Unavailable)?;
            let here = position.line as usize;
            let next = match direction {
                0 | 1 => {
                    let row = if direction == 0 {
                        here.saturating_sub(1)
                    } else {
                        (here + 1).min(layout.lines.len() - 1)
                    };
                    let offset = crate::systems::gui::local::controls::text_edit::caret_on_line(
                        layout,
                        row,
                        position.position[0],
                    );
                    upstream = offset == layout.line_caret_end(row);
                    offset
                }
                2 => layout.lines[here].source_range[0],
                3 => {
                    upstream = true;
                    layout.line_caret_end(here)
                }
                _ => return Err(GuiInputError::Unavailable),
            };
            GuiTextEdit::Selection([
                if extend {
                    anchor
                } else {
                    next
                },
                next,
            ])
        } else {
            edit
        };
        // Enter activates the active item of the group the input drives.
        if matches!(edit, GuiTextEdit::Submit)
            && !self.with_native_text(host, context, |state| state.is_some_and(|s| s.multiline))
            && let Some(disposition) = self.group_key(
                host,
                context,
                view,
                &target,
                GuiPhysicalKey::Enter,
                delivery,
            )?
        {
            return Ok(disposition);
        }
        if target.control.number.is_some()
            && matches!(
                edit,
                GuiTextEdit::Insert(_)
                    | GuiTextEdit::Backspace
                    | GuiTextEdit::Delete
                    | GuiTextEdit::CommitComposition
            )
        {
            context.number_edit = true;
        }
        let input = self.input(host, context, &target, delivery)?;
        enqueue(
            host,
            context.queue_owner,
            fence.target,
            GuiLocalCommand::text(input, fence, edit, upstream)?,
        )?;
        Ok(GuiRoutingDisposition::Routed {
            target: fence.target,
        })
    }
}
