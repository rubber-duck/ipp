//! Physical context/input envelopes. Contexts are connection-owned and never
//! authorize authoring or supply private Core input/path capabilities.

use crate::codec::{Reader, Writer};
use crate::contract::wire_manifest::*;
use crate::world::{gui::GuiTarget, view_queries::CameraAttachmentReference};
use crate::{ProtocolError, host::presentation::PresentationView};
use ipp_core::services::gui_input::GUI_INPUT_MAX_POINTERS;
use ipp_core::services::gui_input::router::{GuiPhysicalButton, GuiPhysicalInput, GuiPhysicalKey};
use ipp_core::systems::gui::local::{
    GuiClientInput, GuiNativeTextState, GuiTextComposition, GuiTextEdit,
};

// Cancellations encode their pointer count in one byte.
const _: () = assert!(GUI_INPUT_MAX_POINTERS <= u8::MAX as usize);

#[cfg(test)]
#[path = "gui_input_tests.rs"]
mod tests;

/// All physical input is fenced to an explicitly selected actual surface.
#[derive(Clone, Debug, PartialEq)]
#[allow(missing_docs)]
pub enum GuiPhysicalRequest {
    /// Client-managed key/text input with an exact native focus fence.
    Client {
        context: u64,
        target: crate::world::gui::GuiTarget,
        generation: u64,
        event: ipp_core::systems::gui::local::GuiClientInput,
    },
    Text {
        context: u64,
        target: crate::world::gui::GuiTarget,
        generation: u64,
        edit: GuiTextEdit,
    },
    Open {
        view: PresentationView,
        presented_pointer_edges: bool,
        blockers: Vec<GuiPickingBlocker>,
    },
    Close(u64),
    Event {
        context: u64,
        input: GuiPhysicalInput,
    },
}

/// Untrusted exact picking-shape identity, never an implicit rendered-mesh blocker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct GuiPickingBlocker {
    pub world: crate::references::WorldReference,
    pub entity: ipp_core::EntityId,
    pub incarnation: u64,
}

/// Fresh eligible wheel hit, independent of whether the GUI consumes the delta.
#[derive(Clone, Debug, PartialEq)]
pub struct GuiInputHit {
    /// Exact World, entity and control component lifetime at routing.
    pub target: crate::world::gui::GuiTarget,
    /// Exact attachment producer path from the presented root to the control.
    pub path: Vec<crate::world::view_queries::CameraAttachmentReference>,
}

/// Fixed target and path-count bytes plus one exact attachment per path entry.
pub fn input_hit_size(path_len: usize) -> Result<usize, ProtocolError> {
    if path_len > crate::world::view_queries::MAX_CAMERA_PATH_DEPTH {
        return Err(ProtocolError::Malformed("camera path depth"));
    }
    Ok(34 + 4 + 40 * path_len)
}

/// One correlated terminal. Applied child counts preserve partial admission;
/// application callbacks consume the independent effect stream and field observation.
#[derive(Clone, Debug, PartialEq)]
#[allow(missing_docs)]
pub enum GuiPhysicalResponse {
    Native {
        context: u64,
        state: Option<Vec<u8>>,
    },
    Opened(u64),
    Closed,
    Routed {
        disposition: u8,
        applied: u32,
        rejected: u32,
        cancelled: u32,
        error: Option<String>,
        remaining: Option<[f32; 2]>,
        native: Option<Vec<u8>>,
        hit: Option<GuiInputHit>,
    },
    Rejected(String),
    Revoked(u64),
    Cancelled {
        context: u64,
        pointers: Vec<u64>,
        focus: bool,
    },
}

wire_enum! {
    physical_request: GuiPhysicalRequest {
        GUI_PHYSICAL_REQUEST_CLIENT => Client {
            context: u64, target: physical_target, generation: u64, event: gui_client_input,
        };
        GUI_PHYSICAL_REQUEST_TEXT => Text {
            context: u64, target: physical_target, generation: u64, edit: native_edit,
        };
        GUI_PHYSICAL_REQUEST_OPEN => Open { view: presentation_view, presented_pointer_edges: boolean, blockers: picking_blockers };
        GUI_PHYSICAL_REQUEST_CLOSE => Close(u64);
        GUI_PHYSICAL_REQUEST_EVENT => Event { context: u64, input: physical_input };
    }
    check validate_client_input;
}

fn validate_client_input(request: &GuiPhysicalRequest) -> Result<(), ProtocolError> {
    if let GuiPhysicalRequest::Client {
        event,
        ..
    } = request
        && !matches!(
            event,
            GuiClientInput::Key { .. } | GuiClientInput::Text { .. }
        )
    {
        return Err(ProtocolError::Malformed("physical client input kind"));
    }

    Ok(())
}

wire_enum! {
    physical_response: GuiPhysicalResponse {
        GUI_PHYSICAL_RESPONSE_OPENED => Opened(u64);
        GUI_PHYSICAL_RESPONSE_CLOSED => Closed;
        GUI_PHYSICAL_RESPONSE_ROUTED => Routed {
            disposition: u8,
            applied: u32,
            rejected: u32,
            cancelled: u32,
            error: [option string],
            remaining: [option [pair f32]],
            native: [option native_bytes],
            hit: [option physical_hit],
        };
        GUI_PHYSICAL_RESPONSE_REJECTED => Rejected(string);
        GUI_PHYSICAL_RESPONSE_REVOKED => Revoked(u64);
        GUI_PHYSICAL_RESPONSE_CANCELLED => Cancelled {
            context: u64, pointers: cancelled_pointers, focus: boolean,
        };
        GUI_PHYSICAL_RESPONSE_NATIVE => Native { context: u64, state: [option native_bytes] };
    }
}

wire_record! {
    physical_target: GuiTarget {
        world: world_reference, entity: entity_id, component: u16, incarnation: u64,
    }
}

wire_record! {
    picking_blocker: GuiPickingBlocker { world: world_reference, entity: entity_id, incarnation: u64 }
}

wire_record! {
    physical_hit: GuiInputHit { target: physical_target, path: camera_path }
}

wire_enum! {
    physical_input: GuiPhysicalInput {
        GUI_PHYSICAL_EVENT_POINTER_DOWN => PointerDown { pointer: u64, point: [pair f32], button: physical_button };
        GUI_PHYSICAL_EVENT_POINTER_MOVE => PointerMove { pointer: u64, point: [pair f32] };
        GUI_PHYSICAL_EVENT_POINTER_UP => PointerUp { pointer: u64, point: [pair f32], button: physical_button };
        GUI_PHYSICAL_EVENT_POINTER_CANCEL => PointerCancel { pointer: u64 };
        GUI_PHYSICAL_EVENT_WHEEL => Wheel { point: [pair f32], delta: [pair f32], shift: boolean };
        GUI_PHYSICAL_EVENT_KEY => Key { key: physical_key, shift: boolean };
        GUI_PHYSICAL_EVENT_BLUR => Blur;
    }
    reject GuiPhysicalInput::Client { .. } | GuiPhysicalInput::Text { .. } => "resolved native input is not wire syntax";
}

wire_enum! {
    physical_button: GuiPhysicalButton {
        GUI_PHYSICAL_BUTTON_PRIMARY => Primary;
        GUI_PHYSICAL_BUTTON_SECONDARY => Secondary;
        GUI_PHYSICAL_BUTTON_AUXILIARY => Auxiliary;
    }
    invalid "physical pointer button";
}

wire_enum! {
    physical_key: GuiPhysicalKey {
        GUI_PHYSICAL_KEY_TAB => Tab;
        GUI_PHYSICAL_KEY_BACK_TAB => BackTab;
        GUI_PHYSICAL_KEY_ENTER => Enter;
        GUI_PHYSICAL_KEY_SPACE => Space;
        GUI_PHYSICAL_KEY_ESCAPE => Escape;
        GUI_PHYSICAL_KEY_LEFT => Left;
        GUI_PHYSICAL_KEY_RIGHT => Right;
        GUI_PHYSICAL_KEY_UP => Up;
        GUI_PHYSICAL_KEY_DOWN => Down;
        GUI_PHYSICAL_KEY_HOME => Home;
        GUI_PHYSICAL_KEY_END => End;
        GUI_PHYSICAL_KEY_CONTEXT_MENU => ContextMenu;
        GUI_PHYSICAL_KEY_F10 => F10;
        GUI_PHYSICAL_KEY_CHARACTER => Character(typeahead);
    }
    invalid "physical key";
}

wire_enum! {
    native_edit: GuiTextEdit {
        GUI_NATIVE_EDIT_INSERT => Insert(text);
        GUI_NATIVE_EDIT_NAVIGATE => Navigate { direction: u8, extend: boolean };
        GUI_NATIVE_EDIT_REPLACE_RANGE => ReplaceRange { range: [pair u32], text: text };
        GUI_NATIVE_EDIT_SELECTION => Selection([pair u32]);
        GUI_NATIVE_EDIT_COMPOSE => Compose(text_composition);
        GUI_NATIVE_EDIT_COMMIT_COMPOSITION => CommitComposition;
        GUI_NATIVE_EDIT_CANCEL_COMPOSITION => CancelComposition;
        GUI_NATIVE_EDIT_BACKSPACE => Backspace;
        GUI_NATIVE_EDIT_DELETE => Delete;
        GUI_NATIVE_EDIT_LEFT => Left;
        GUI_NATIVE_EDIT_RIGHT => Right;
        GUI_NATIVE_EDIT_HOME => Home;
        GUI_NATIVE_EDIT_END => End;
        GUI_NATIVE_EDIT_SELECT_ALL => SelectAll;
        GUI_NATIVE_EDIT_SUBMIT => Submit;
    }
    invalid "native edit";
}

wire_record! {
    text_composition: GuiTextComposition { text: text, selection: [pair u32] }
}

impl Reader<'_> {
    pub(crate) fn gui_physical_request(&mut self) -> Result<GuiPhysicalRequest, ProtocolError> {
        self.framed("physical input trailing bytes", Self::physical_request)
    }

    pub(crate) fn gui_physical_response(&mut self) -> Result<GuiPhysicalResponse, ProtocolError> {
        self.framed("physical response trailing bytes", Self::physical_response)
    }

    fn picking_blockers(&mut self) -> Result<Vec<GuiPickingBlocker>, ProtocolError> {
        let count = self.count(crate::MAX_MESSAGE_BYTES / 32)?;

        if count > self.bytes.len().saturating_sub(self.at) / 32 {
            return Err(ProtocolError::Malformed("truncated physical blockers"));
        }

        (0..count).map(|_| self.picking_blocker()).collect()
    }

    fn native_bytes(&mut self) -> Result<Vec<u8>, ProtocolError> {
        self.bytes_bounded(crate::MAX_MESSAGE_BYTES)
    }

    fn cancelled_pointers(&mut self) -> Result<Vec<u64>, ProtocolError> {
        let count = usize::from(self.u8()?);

        if count > GUI_INPUT_MAX_POINTERS {
            return Err(ProtocolError::Malformed("physical cancellation count"));
        }

        (0..count).map(|_| self.u64()).collect()
    }

    fn typeahead(&mut self) -> Result<char, ProtocolError> {
        char::from_u32(self.u32()?)
            .filter(|value| value.is_alphanumeric())
            .ok_or(ProtocolError::Malformed("typeahead character"))
    }
}

impl Writer {
    pub(crate) fn gui_physical_request(
        &mut self,
        request: &GuiPhysicalRequest,
    ) -> Result<(), ProtocolError> {
        self.framed(|writer| writer.physical_request(request))
    }

    pub(crate) fn gui_physical_response(
        &mut self,
        response: &GuiPhysicalResponse,
    ) -> Result<(), ProtocolError> {
        self.framed(|writer| writer.physical_response(response))
    }

    fn typeahead(&mut self, value: &char) -> Result<(), ProtocolError> {
        if !value.is_alphanumeric() {
            return Err(ProtocolError::Malformed("typeahead character"));
        }

        self.u32(*value as u32)
    }

    fn picking_blockers(&mut self, blockers: &[GuiPickingBlocker]) -> Result<(), ProtocolError> {
        self.count(blockers.len(), crate::MAX_MESSAGE_BYTES / 32)?;

        for blocker in blockers {
            self.picking_blocker(blocker)?;
        }

        Ok(())
    }

    fn native_bytes(&mut self, bytes: &[u8]) -> Result<(), ProtocolError> {
        self.count(bytes.len(), crate::MAX_MESSAGE_BYTES)?;
        self.raw(bytes)
    }

    fn cancelled_pointers(&mut self, pointers: &[u64]) -> Result<(), ProtocolError> {
        if pointers.len() > GUI_INPUT_MAX_POINTERS {
            return Err(ProtocolError::Malformed("physical cancellation count"));
        }
        self.u8(pointers.len() as u8)?;

        for pointer in pointers {
            self.u64(*pointer)?;
        }

        Ok(())
    }

    fn camera_path(&mut self, path: &[CameraAttachmentReference]) -> Result<(), ProtocolError> {
        input_hit_size(path.len())?;
        self.u32(path.len() as u32)?;

        for edge in path {
            self.camera_attachment(edge)?;
        }

        Ok(())
    }

    fn native_state(&mut self, state: &GuiNativeTextState) -> Result<(), ProtocolError> {
        self.world_reference(state.fence.target.world.into())?;
        self.u64(state.fence.target.entity.to_bits())?;
        self.u16(state.fence.target.component)?;
        self.u64(state.fence.target.incarnation)?;
        self.u64(state.fence.generation)?;
        self.string(&state.text)?;
        self.u32(state.selection[0])?;
        self.u32(state.selection[1])?;
        self.u8(u8::from(state.masked))?;
        self.u8(u8::from(state.client_input))?;
        self.u8(u8::from(state.composition.is_some()))?;
        if let Some(composition) = &state.composition {
            self.text_composition(composition)?;
        }
        self.u8(u8::from(state.multiline))?;
        self.u8(u8::from(state.read_only))?;
        self.u8(state.purpose as u8)?;
        self.u8(u8::from(state.caret_bounds.is_some()))?;
        if let Some(bounds) = state.caret_bounds {
            for value in bounds {
                self.f32(value)?;
            }
        }
        Ok(())
    }
}

/// Allocation-free sizing before reserving the same connection's encoding credit.
pub fn native_state_size(state: &GuiNativeTextState) -> Result<usize, ProtocolError> {
    let mut writer = Writer::measuring();
    writer.native_state(state)?;
    Ok(writer.len())
}

/// Encode only after the owner reserved payload plus simultaneous outer framing storage.
pub fn encode_native_state(state: &GuiNativeTextState) -> Result<Vec<u8>, ProtocolError> {
    let mut writer = Writer::new(Vec::with_capacity(native_state_size(state)?));
    writer.native_state(state)?;
    Ok(writer.0)
}
