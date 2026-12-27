//! Host request framing and codec.

use super::worlds::{read_system_selection, write_system_selection};
use super::{
    HOST_REQUEST_MAGIC, HostRequest, HostRequestBody, MAX_GRAPH_METADATA_PAGE, WorldCreateOptions,
};
use crate::codec::{Reader, Writer};
use crate::contract::wire_manifest::*;
use crate::{MAX_MESSAGE_BYTES, ProtocolError};
use ipp_core::services::world_serialization::WorldGraphNodeId;
use std::collections::BTreeMap;

wire_enum! {
    host_request_body: HostRequestBody {
        HOST_REQUEST_ASSET_EXPORT => AssetExport(asset_export_request);
        HOST_REQUEST_LIST_WORLDS => ListWorlds { after: u64 };
        HOST_REQUEST_CREATE_WORLD => CreateWorld { options: create_options, temporary: boolean };
        HOST_REQUEST_OPEN_WORLD => OpenWorld(world_reference);
        HOST_REQUEST_RESOLVE_WORLD => ResolveWorld(world_selector);
        HOST_REQUEST_BIND_OUTPUT => BindOutput { world: world_reference, entity: u64, kind: output_kind };
        HOST_REQUEST_RESOLVE_OUTPUT => ResolveOutput(output_reference);
        HOST_REQUEST_SET_ROOT_OUTPUT => SetRootOutput { output: output_reference, viewport: viewport };
        HOST_REQUEST_CLEAR_ROOT_OUTPUT => ClearRootOutput(root_binding);
        HOST_REQUEST_GET_ROOT_OUTPUT_BINDING => GetRootOutputBinding(world_reference);
        HOST_REQUEST_PRESENTATION => Presentation(presentation_request);
        HOST_REQUEST_PROFILE => Profile(profile_request);
        HOST_REQUEST_GUI_INPUT => GuiInput(gui_physical_request);
        HOST_REQUEST_RENAME_WORLD => RenameWorld {
            world: world_selector, symbolic_id: string,
        };
        HOST_REQUEST_DESTROY_WORLD => DestroyWorld(world_reference);
        HOST_REQUEST_DETACH_WORLD => DetachWorld { session: u64 };
        HOST_REQUEST_SAVE_WORLD => SaveWorld { session: u64 };
        HOST_REQUEST_BEGIN_WORLD_LOAD => BeginWorldLoad { bytes: u64 };
        HOST_REQUEST_WRITE_WORLD_LOAD => WriteWorldLoad { job: u64, offset: u64, bytes: bytes };
        HOST_REQUEST_FINISH_WORLD_LOAD => FinishWorldLoad {
            job: u64, symbolic_id: [option string],
        };
        HOST_REQUEST_INSPECT_WORLD_LOAD => InspectWorldLoad { job: u64, offset: u32 };
        HOST_REQUEST_SET_WORLD_LOAD_NAMES => SetWorldLoadNames { job: u64, names: graph_names };
        HOST_REQUEST_READ_WORLD_LOAD_BINDINGS => ReadWorldLoadBindings { job: u64, offset: u32 };
        HOST_REQUEST_ACKNOWLEDGE_WORLD_LOAD => AcknowledgeWorldLoad { job: u64 };
        HOST_REQUEST_CANCEL_WORLD_TRANSFER => CancelWorldTransfer { job: u64 };
    }
}

wire_record! {
    create_options: WorldCreateOptions {
        symbolic_id: string,
        selected_systems: [read_system_selection, write_system_selection],
        canvas: [option canvas_state],
    }
}

impl Reader<'_> {
    fn graph_names(&mut self) -> Result<BTreeMap<WorldGraphNodeId, String>, ProtocolError> {
        let count = self.count(MAX_GRAPH_METADATA_PAGE)?;
        let mut names = BTreeMap::new();

        for _ in 0..count {
            if names
                .insert(WorldGraphNodeId(self.u32()?), self.string()?)
                .is_some()
            {
                return Err(ProtocolError::Malformed("duplicate graph rename"));
            }
        }

        Ok(names)
    }
}

impl Writer {
    fn graph_names(
        &mut self,
        names: &BTreeMap<WorldGraphNodeId, String>,
    ) -> Result<(), ProtocolError> {
        self.count(names.len(), MAX_GRAPH_METADATA_PAGE)?;

        for (node, name) in names {
            self.u32(node.0)?;
            self.string(name)?;
        }

        Ok(())
    }
}

/// Validate and decode one connection-scoped Host request.
pub fn decode_host_request(bytes: &[u8], connection: u64) -> Result<HostRequest, ProtocolError> {
    let mut reader = host_reader(bytes, HOST_REQUEST_MAGIC, connection)?;
    let request_id = reader.u64()?;
    if request_id == 0 {
        return Err(ProtocolError::Malformed("zero Host request"));
    }
    let body = reader.host_request_body()?;
    if reader.at != bytes.len() {
        return Err(ProtocolError::Malformed("trailing Host bytes"));
    }
    Ok(HostRequest {
        connection,
        request_id,
        body,
    })
}

/// Encode one bounded Host operation.
pub fn encode_host_request(request: &HostRequest) -> Result<Vec<u8>, ProtocolError> {
    let mut writer = host_writer(HOST_REQUEST_MAGIC, request.connection, request.request_id)?;
    if request.request_id == 0 {
        return Err(ProtocolError::Malformed("zero Host request"));
    }
    writer.host_request_body(&request.body)?;
    Ok(writer.0)
}

pub(super) fn host_reader<'a>(
    bytes: &'a [u8],
    magic: &[u8; 8],
    connection: u64,
) -> Result<Reader<'a>, ProtocolError> {
    if bytes.len() > MAX_MESSAGE_BYTES {
        return Err(ProtocolError::Limit("Host message"));
    }
    let mut reader = Reader {
        bytes,
        at: 0,
    };
    if reader.take(8)? != magic {
        return Err(ProtocolError::Malformed("Host envelope"));
    }
    if connection == 0 || reader.u64()? != connection {
        return Err(ProtocolError::SessionMismatch);
    }
    Ok(reader)
}

fn host_writer(magic: &[u8; 8], connection: u64, request_id: u64) -> Result<Writer, ProtocolError> {
    if connection == 0 {
        return Err(ProtocolError::SessionMismatch);
    }
    let mut writer = Writer::new(Vec::new());
    writer.raw(magic)?;
    writer.u64(connection)?;
    writer.u64(request_id)?;
    Ok(writer)
}
