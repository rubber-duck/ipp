//! Primary press, captured motion, drag ownership and release.

use super::delivery::enqueue;
use super::feedback::interaction_part;
use super::queries::{Located, hit, local_point, locate, refresh};
use super::scroll::{scroll_offset, scroll_targets};
use super::{Drag, GuiInputRouter, GuiRoutingContext, Pointer, RoutingResult, Target};
use crate::services::gui_input::query::project_composed_point;
use crate::services::gui_input::router::{GuiRoutingDelivery, GuiRoutingDisposition, group};
use crate::services::gui_input::{GUI_INPUT_MAX_POINTERS, GuiInputError};
use crate::systems::canvas::{CanvasAxis, CanvasHitKind};
use crate::systems::gui::local::controls::slider::GuiDialDrag;
use crate::systems::gui::local::{
    GuiControlKind, GuiInteractionUpdate, GuiLocalAction, GuiLocalCommand,
};
use crate::{HostRuntime, ViewDescriptor, ViewQueryTarget};

impl GuiInputRouter {
    pub(super) fn pointer_down(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        query: ViewQueryTarget,
        pointer: u64,
        point: [f32; 2],
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> RoutingResult {
        self.cancel_pointer(host, context, pointer, delivery)?;
        // A panel is opaque to the scene: a press on its content that
        // selects no control is blocked, as for the other buttons.
        let target = match locate(host, query, point, &context.blockers)? {
            Located::Target(target) => target,
            Located::Panel => return Ok(GuiRoutingDisposition::Blocked),
            Located::Miss => return Ok(GuiRoutingDisposition::Miss),
        };
        // A press on a range takes one thumb, which it focuses and drags.
        let target = self.pointed_part(host, context, query, target, point, true)?;
        if context.pointers.len() >= GUI_INPUT_MAX_POINTERS {
            return Err(GuiInputError::Capacity);
        }
        let identity = target.control.record.target;
        if context
            .pointers
            .values()
            .any(|active| active.pressed && active.target.control.record.target == identity)
        {
            return Ok(GuiRoutingDisposition::Blocked);
        }
        // A press on a control that does not take focus leaves focus,
        // including a focused text input's, where it is, and so does
        // a press on a colour control's swatch, which is no part.
        if target.control.record.focusable
            && !matches!(
                target.control.record.kind,
                GuiControlKind::ScrollView | GuiControlKind::VirtualList
            )
            && (target.control.color.is_none() || target.focus_part.is_some())
        {
            self.focus(host, context, target.clone(), false, delivery)?;
        }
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
                target: target.clone(),
                lease: lease.clone(),
                pressed: true,
                tap: true,
                drag: None,
            },
        );
        enqueue(host, context.queue_owner, identity, command)?;
        let (command, _) = self.feedback(
            host,
            context,
            &target,
            pointer,
            Some(lease.clone()),
            GuiInteractionUpdate::Press,
            delivery,
        )?;
        enqueue(host, context.queue_owner, identity, command)?;
        let (command, _) = self.feedback(
            host,
            context,
            &target,
            pointer,
            Some(lease.clone()),
            GuiInteractionUpdate::Capture,
            delivery,
        )?;
        enqueue(host, context.queue_owner, identity, command)?;
        self.service
            .set_pointer_capture(&context.context, pointer, Some(identity))?;
        let drag = self.start_drag(host, context, &target, query, point, delivery)?;
        context
            .pointers
            .get_mut(&pointer)
            .expect("retained pointer candidate")
            .drag = drag;
        Ok(GuiRoutingDisposition::Routed {
            target: identity,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn pointer_move(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        view: ViewDescriptor,
        query: ViewQueryTarget,
        pointer: u64,
        point: [f32; 2],
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> RoutingResult {
        if let Some(mut active) = context.pointers.get(&pointer).cloned() {
            let identity = active.target.control.record.target;
            if active.pressed {
                // A captured ray can miss a curved shell. Keep ownership and
                // the last drag coordinate until a valid continuation returns.
                if project_composed_point(
                    host,
                    query,
                    &active.target.path,
                    point,
                    true,
                    active.target.control.hit.layer,
                )
                .map_err(|_| GuiInputError::StalePath)?
                .is_none()
                {
                    return Ok(GuiRoutingDisposition::Routed {
                        target: identity,
                    });
                }
                match active.drag.clone() {
                    Some(Drag::Content {
                        targets,
                        origin,
                        last,
                        active: scrolling,
                    }) => {
                        let targets = targets
                            .iter()
                            .map(|target| refresh(host, view, target))
                            .collect::<Result<Vec<_>, _>>()?;
                        let travel = [point[0] - origin[0], point[1] - origin[1]];
                        let axis = usize::from(travel[1].abs() >= travel[0].abs());
                        let winner = if scrolling {
                            Some(0)
                        } else if travel[0].hypot(travel[1]) > 0.01 {
                            targets.iter().position(|target| {
                                target
                                    .control
                                    .record
                                    .scroll()
                                    .is_some_and(|(_, capacity)| capacity[axis] > 0.0)
                            })
                        } else {
                            None
                        };
                        if let Some(winner) = winner {
                            if active.tap {
                                self.disarm_tap(host, context, pointer, &mut active, delivery)?;
                            }
                            let targets = targets[winner..].to_vec();
                            let before = local_point(host, query, &targets[0], last)?;
                            let after = local_point(host, query, &targets[0], point)?;
                            self.scroll(
                                host,
                                context,
                                &targets,
                                std::array::from_fn(|axis| before[axis] - after[axis]),
                                Some(pointer),
                                delivery,
                            )?;
                            active.drag = Some(Drag::Content {
                                targets,
                                origin,
                                last: point,
                                active: true,
                            });
                        }
                    }
                    Some(Drag::Text) => {
                        self.caret(host, context, &active.target, query, point, true, delivery)?
                    }
                    Some(Drag::Slider(offset)) => self.slide(
                        host,
                        context,
                        &active.target,
                        query,
                        point,
                        offset,
                        delivery,
                    )?,
                    Some(Drag::Color(part)) => {
                        self.pick(host, context, &active.target, query, point, part, delivery)?
                    }
                    Some(Drag::Dial(drag)) => {
                        let turned =
                            self.turn(host, context, &active.target, query, point, drag, delivery)?;
                        active.drag = Some(Drag::Dial(turned));
                    }
                    Some(Drag::Scroll {
                        axis,
                        grab,
                    }) => {
                        let local = local_point(host, query, &active.target, point)?;
                        let bar = active.target.control.scroll_bars[axis]
                            .ok_or(GuiInputError::Unavailable)?;
                        let offset = bar.offset_for_thumb(local[axis] - grab);
                        let input = self.input(host, context, &active.target, delivery)?;
                        enqueue(
                            host,
                            context.queue_owner,
                            identity,
                            GuiLocalCommand::scroll_axis(input, axis, offset)?,
                        )?;
                        let mut delta = [0.0; 2];
                        delta[axis] = offset - scroll_offset(&active.target)[axis];
                        self.disarm_scrolled_taps(
                            host,
                            context,
                            std::slice::from_ref(&active.target),
                            delta,
                            Some(pointer),
                            delivery,
                        )?;
                    }
                    None => {}
                }
                if active.tap
                    && matches!(
                        active.target.control.record.kind,
                        GuiControlKind::Button | GuiControlKind::Checkbox
                    )
                    && !hit(host, query, point, &context.blockers)?.is_some_and(|target| {
                        target.control.record.target == identity
                            && target.path == active.target.path
                    })
                {
                    self.disarm_tap(host, context, pointer, &mut active, delivery)?;
                }
                context.pointers.insert(pointer, active);
                return Ok(GuiRoutingDisposition::Routed {
                    target: identity,
                });
            }
            context.pointers.insert(pointer, active);
        }
        let target = hit(host, query, point, &context.blockers)?
            .map(|target| self.pointed_part(host, context, query, target, point, false))
            .transpose()?;
        if context
            .pointers
            .get(&pointer)
            .map(|active| active.target.control.record.target)
            != target.as_ref().map(|target| target.control.record.target)
        {
            self.leave_hover(host, context, pointer, delivery)?;
            if let Some(target) = target {
                let identity = target.control.record.target;
                self.enter_hover(host, context, pointer, target, delivery)?;
                return Ok(GuiRoutingDisposition::Routed {
                    target: identity,
                });
            }
        } else if let Some(target) = target
            && let Some(active) = context.pointers.get(&pointer).cloned()
            && interaction_part(&active.target) != interaction_part(&target)
        {
            // Moving between a control's body, its scroll bar parts and
            // its focus parts keeps the hover and names the part now
            // under the pointer.
            let identity = target.control.record.target;
            let (command, _) = self.feedback(
                host,
                context,
                &target,
                pointer,
                Some(active.lease.clone()),
                GuiInteractionUpdate::Hover(true),
                delivery,
            )?;
            context
                .pointers
                .get_mut(&pointer)
                .expect("hovering pointer")
                .target = target;
            enqueue(host, context.queue_owner, identity, command)?;
            return Ok(GuiRoutingDisposition::Routed {
                target: identity,
            });
        }
        Ok(GuiRoutingDisposition::Unhandled)
    }

    pub(super) fn pointer_up(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        query: ViewQueryTarget,
        pointer: u64,
        point: [f32; 2],
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> RoutingResult {
        let Some(active) = context.pointers.get(&pointer).cloned() else {
            return Ok(GuiRoutingDisposition::Unhandled);
        };
        let identity = active.target.control.record.target;
        let same = hit(host, query, point, &context.blockers)?.is_some_and(|target| {
            target.control.record.target == identity && target.path == active.target.path
        });
        let (command, _) = self.feedback(
            host,
            context,
            &active.target,
            pointer,
            Some(active.lease.clone()),
            GuiInteractionUpdate::Release,
            delivery,
        )?;
        enqueue(host, context.queue_owner, identity, command)?;
        if active.pressed && active.tap && same {
            let action = match active.target.control.record.kind {
                GuiControlKind::Button => Some(GuiLocalAction::Press),
                GuiControlKind::Checkbox => Some(GuiLocalAction::Toggle),
                _ => None,
            };
            if let Some(action) = action {
                self.action(host, context, &active.target, action, delivery)?;
            }
        }
        let (command, _) = self.feedback(
            host,
            context,
            &active.target,
            pointer,
            Some(active.lease),
            GuiInteractionUpdate::Cancel,
            delivery,
        )?;
        enqueue(host, context.queue_owner, identity, command)?;
        self.service
            .set_pointer_capture(&context.context, pointer, None)?;
        context.pointers.remove(&pointer);
        Ok(GuiRoutingDisposition::Routed {
            target: identity,
        })
    }

    /// A secondary press on a control focuses it as a primary press does and
    /// requests a context at the press point in its canvas. Panel content
    /// without an eligible control is blocked, as for any press.
    pub(super) fn pointer_context(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        query: ViewQueryTarget,
        point: [f32; 2],
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<GuiRoutingDisposition, GuiInputError> {
        let target = match locate(host, query, point, &context.blockers)? {
            Located::Target(target) => target,
            Located::Panel => return Ok(GuiRoutingDisposition::Blocked),
            Located::Miss => return Ok(GuiRoutingDisposition::Miss),
        };
        if target.control.record.focusable
            && !matches!(
                target.control.record.kind,
                GuiControlKind::ScrollView | GuiControlKind::VirtualList
            )
        {
            self.focus(host, context, target.clone(), false, delivery)?;
        }
        // The press point on the plane of the target's own layer.
        let layer = target.control.hit.layer;
        let canvas = project_composed_point(host, query, &target.path, point, true, layer)
            .map_err(|_| GuiInputError::StalePath)?
            .ok_or(GuiInputError::Unavailable)?;
        self.request_context(host, context, &target, canvas.point, delivery)?;
        Ok(GuiRoutingDisposition::Routed {
            target: target.control.record.target,
        })
    }

    fn start_drag(
        &mut self,
        host: &mut HostRuntime,
        context: &mut GuiRoutingContext,
        target: &Target,
        query: ViewQueryTarget,
        point: [f32; 2],
        delivery: &mut dyn GuiRoutingDelivery,
    ) -> Result<Option<Drag>, GuiInputError> {
        let local = local_point(host, query, target, point)?;
        // A press on a numeric input's step part steps it and holds the
        // part, which repeats on the World's clock until released.
        if let Some(step) = target.step {
            let input = self.input(host, context, target, delivery)?;
            enqueue(
                host,
                context.queue_owner,
                target.control.record.target,
                GuiLocalCommand::number_part(input, step)?,
            )?;
            return Ok(None);
        }
        // Placing a caret needs the input's focus.
        if target.control.record.kind == GuiControlKind::TextInput
            && target.control.record.focusable
        {
            self.caret(host, context, target, query, point, false, delivery)?;
            return Ok(Some(Drag::Text));
        }
        // A press on a colour control's surface sets that surface's
        // channels at the pointer and drags them; the swatch takes none.
        if target.control.color.is_some() {
            let Some(part) = target.focus_part else {
                return Ok(None);
            };
            self.pick(host, context, target, query, point, part, delivery)?;
            return Ok(Some(Drag::Color(part)));
        }
        // A press on the thumb keeps its grab offset along the rail; a press
        // elsewhere on the control jumps the thumb to the pointer. A press on
        // a dial leaves its value and starts a relative drag from there.
        if target.control.record.kind == GuiControlKind::Slider {
            let slider = target.control.slider.ok_or(GuiInputError::Unavailable)?;
            if slider.dial_travel.is_some() {
                let crate::systems::gui::presentation::GuiRoutingValue::Scalar(current) =
                    target.control.record.value
                else {
                    return Err(GuiInputError::Unavailable);
                };
                return Ok(Some(Drag::Dial(GuiDialDrag {
                    origin: local[1],
                    start: slider.fraction(current),
                })));
            }
            let rect = match (slider.range, target.focus_part) {
                (Some(range), Some(part)) => range.thumb_rects[part.min(1) as usize],
                _ => slider.thumb_rect,
            };
            let grabbing = (0..2)
                .all(|axis| local[axis] >= rect[axis] && local[axis] < rect[axis] + rect[axis + 2]);
            let axis = slider.axis;
            let offset = if grabbing {
                local[axis] - rect[axis] - rect[axis + 2] * 0.5
            } else {
                0.0
            };
            if !grabbing {
                self.slide(host, context, target, query, point, offset, delivery)?;
            }
            return Ok(Some(Drag::Slider(offset)));
        }
        let (axis, thumb) = match target.part {
            CanvasHitKind::ScrollTrack {
                axis,
            } => (axis, false),
            CanvasHitKind::ScrollThumb {
                axis,
            } => (axis, true),
            _ => {
                let targets = scroll_targets(host, query, point, &context.blockers)?;
                return Ok((!targets.is_empty()).then_some(Drag::Content {
                    targets,
                    origin: point,
                    last: point,
                    active: false,
                }));
            }
        };
        let axis = match axis {
            CanvasAxis::Horizontal => 0,
            CanvasAxis::Vertical => 1,
        };
        let bar = target.control.scroll_bars[axis].ok_or(GuiInputError::Unavailable)?;
        if thumb {
            return Ok(Some(Drag::Scroll {
                axis,
                grab: local[axis] - bar.thumb_start(),
            }));
        }
        let mut delta = [0.0; 2];
        delta[axis] = if local[axis] < bar.thumb_start() {
            -bar.page
        } else {
            bar.page
        };
        self.scroll(
            host,
            context,
            std::slice::from_ref(target),
            delta,
            None,
            delivery,
        )?;
        Ok(None)
    }
}
