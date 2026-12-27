//! Host response codec, independent of simulation frame envelopes.

use super::requests::host_reader;
use super::{
    HOST_RESPONSE_MAGIC, HostResponse, HostResponseBody, MAX_GRAPH_BINDING_PAGE,
    MAX_GRAPH_METADATA_PAGE,
};
use crate::ProtocolError;
use crate::contract::wire_manifest::*;
use crate::{
    codec::{Reader, Writer},
    references::WorldReference,
};
use ipp_core::services::world_serialization::{WorldGraphNodeDescriptor, WorldGraphNodeId};

/// Encode a Host result independently of simulation frame envelopes.
pub fn encode_host_response(response: &HostResponse) -> Result<Vec<u8>, ProtocolError> {
    let mut bytes = Vec::with_capacity(encoded_host_response_size(response)?);
    encode_host_response_into(response, &mut bytes)?;
    Ok(bytes)
}

/// Measure the response without allocating its encoded storage.
pub fn encoded_host_response_size(response: &HostResponse) -> Result<usize, ProtocolError> {
    let mut writer = Writer::measuring();
    write_host_response(response, &mut writer)?;
    Ok(writer.len())
}

/// Encode into exclusively reserved storage. Failure publishes no partial response.
pub fn encode_host_response_into(
    response: &HostResponse,
    bytes: &mut Vec<u8>,
) -> Result<(), ProtocolError> {
    bytes.clear();
    let mut writer = Writer::new(std::mem::take(bytes));
    let result = write_host_response(response, &mut writer);
    *bytes = writer.0;
    if result.is_err() {
        bytes.clear();
    }
    result
}

wire_enum! {
    host_response_body: HostResponseBody {
        HOST_RESPONSE_ASSET_EXPORT => AssetExport(asset_export_response);
        HOST_RESPONSE_ROOT_BINDING => RootBinding([option root_binding]);
        HOST_RESPONSE_PRESENTATION => Presentation(presentation_response);
        HOST_RESPONSE_PROFILE => Profile(profile_response);
        HOST_RESPONSE_GUI_INPUT => GuiInput(gui_physical_response);
        HOST_RESPONSE_WORLDS => Worlds { worlds: [list world_descriptor; 32], next: u64 };
        HOST_RESPONSE_CREATED => Created { world: world_descriptor, reference: world_reference };
        HOST_RESPONSE_ATTACHED => Attached {
            world: world_descriptor,
            session: u64,
            manifest: world_manifest,
            reference: world_reference,
        };
        HOST_RESPONSE_WORLD_REFERENCE => WorldReference(world_reference);
        HOST_RESPONSE_OUTPUT_REFERENCE => OutputReference(output_reference);
        HOST_RESPONSE_WORLD => World(world_descriptor);
        HOST_RESPONSE_COMPLETE => Complete;
        HOST_RESPONSE_ERROR => Error(string);
        HOST_RESPONSE_WORLD_GRAPH_PAGE => WorldGraphPage {
            job: u64, root: graph_node_id, total: u32, offset: u32,
            nodes: [list graph_node; MAX_GRAPH_METADATA_PAGE],
        };
        HOST_RESPONSE_WORLD_GRAPH_LOADED => WorldGraphLoaded { job: u64, root: world_reference, total: u32 };
        HOST_RESPONSE_WORLD_GRAPH_BINDINGS => WorldGraphBindings {
            job: u64, offset: u32, bindings: [list graph_binding; MAX_GRAPH_BINDING_PAGE],
        };
        HOST_RESPONSE_DETACHED => Detached { session: u64, reason: string };
        HOST_RESPONSE_TRANSFER => Transfer { job: u64 };
        HOST_RESPONSE_READ => Read { reference: bulk_reference, length: [option u64] };
    }
}

wire_record! {
    graph_node: WorldGraphNodeDescriptor { id: graph_node_id, metadata: world_metadata }
}

impl Reader<'_> {
    fn graph_node_id(&mut self) -> Result<WorldGraphNodeId, ProtocolError> {
        Ok(WorldGraphNodeId(self.u32()?))
    }

    fn graph_binding(&mut self) -> Result<(WorldGraphNodeId, WorldReference), ProtocolError> {
        Ok((self.graph_node_id()?, self.world_reference()?))
    }
}

impl Writer {
    fn graph_node_id(&mut self, node: &WorldGraphNodeId) -> Result<(), ProtocolError> {
        self.u32(node.0)
    }

    fn graph_binding(
        &mut self,
        (node, world): &(WorldGraphNodeId, WorldReference),
    ) -> Result<(), ProtocolError> {
        self.graph_node_id(node)?;
        self.world_reference(*world)
    }
}

fn write_host_response(response: &HostResponse, writer: &mut Writer) -> Result<(), ProtocolError> {
    if response.connection == 0 {
        return Err(ProtocolError::SessionMismatch);
    }
    writer.raw(HOST_RESPONSE_MAGIC)?;
    writer.u64(response.connection)?;
    writer.u64(response.request_id)?;
    writer.host_response_body(&response.body)
}

/// Validate and decode a result for the selected Host connection.
pub fn decode_host_response(bytes: &[u8], connection: u64) -> Result<HostResponse, ProtocolError> {
    let mut reader = host_reader(bytes, HOST_RESPONSE_MAGIC, connection)?;
    let request_id = reader.u64()?;
    let body = reader.host_response_body()?;
    if reader.at != bytes.len() {
        return Err(ProtocolError::Malformed("trailing Host bytes"));
    }
    Ok(HostResponse {
        connection,
        request_id,
        body,
    })
}
