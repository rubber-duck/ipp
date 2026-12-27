//! World creation options, admission manifests and selectors carried
//! by Host requests and responses.

use crate::ProtocolError;
use crate::codec::{Reader, Writer};
use crate::contract::wire_manifest::*;
use ipp_core::{WorldDescriptor, WorldId, WorldMetadata, WorldPersistentId, WorldSelector};

/// Owned wire-facing creation request; remote names resolve against Host factories.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldCreateOptions {
    /// Host-unique symbolic name, or empty for automatic naming.
    pub symbolic_id: String,
    /// Built-in System names the World instantiates, exactly. The wire keeps
    /// absence representable only so the Host can refuse it: there is no
    /// default selection.
    pub selected_systems: Option<Vec<String>>,
    /// Initial canvas extent and density, accepted only when the selection
    /// includes the Canvas System; absent selects the defaults.
    pub canvas: Option<ipp_core::CanvasState>,
}

impl WorldCreateOptions {
    /// Automatically named options for this selection.
    pub fn new(selected_systems: Vec<String>) -> Self {
        Self {
            symbolic_id: String::new(),
            selected_systems: Some(selected_systems),
            canvas: None,
        }
    }
}

/// Selected World admission, independent of the compiled target schema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldManifest {
    /// Resolved System identities in execution order.
    pub systems: Vec<String>,
    /// Admitted compiled component identities.
    pub components: Vec<u16>,
    /// Stable operation identities in the Host control contract.
    pub operations: Vec<u8>,
}

impl WorldManifest {
    /// Copy a published World's immutable manifest into an owned wire reply.
    pub fn from_core(manifest: &ipp_core::systems::WorldManifest) -> Self {
        use ipp_core::systems::WorldOperation;
        Self {
            systems: manifest
                .systems()
                .iter()
                .map(|system| system.0.to_owned())
                .collect(),
            components: manifest.components().collect(),
            operations: manifest
                .operations()
                .map(|operation| match operation {
                    WorldOperation::EntityLinks => 0,
                    // Operation 1 is retired; retired identifiers are never reused.
                    WorldOperation::Animation => 2,
                    WorldOperation::JointAnimation => 3,
                    WorldOperation::Constraints => 4,
                    WorldOperation::LookAt => 5,
                    WorldOperation::Geometry => 6,
                    WorldOperation::Rendering => 7,
                    WorldOperation::Camera => 8,
                    WorldOperation::Surface => 9,
                    WorldOperation::Gui => 10,
                    WorldOperation::Particles => 11,
                    WorldOperation::Physics => 13,
                    WorldOperation::Canvas => 12,
                })
                .collect(),
        }
    }
}

pub(super) fn read_system_selection(
    reader: &mut Reader<'_>,
) -> Result<Option<Vec<String>>, ProtocolError> {
    if !reader.boolean()? {
        return Ok(None);
    }
    let count = reader.count(1024)?;
    let mut selected = Vec::with_capacity(count);
    for _ in 0..count {
        let name = reader.string()?;
        if name.is_empty() || selected.contains(&name) {
            return Err(ProtocolError::Malformed("selected system"));
        }
        selected.push(name);
    }
    Ok(Some(selected))
}

pub(super) fn write_system_selection(
    writer: &mut Writer,
    selected: &Option<Vec<String>>,
) -> Result<(), ProtocolError> {
    writer.u8(u8::from(selected.is_some()))?;
    if let Some(selected) = selected {
        writer.count(selected.len(), 1024)?;
        for name in selected {
            writer.string(name)?;
        }
    }
    Ok(())
}

/// Accept a standalone World session's hello and append that World's admission manifest.
pub fn accept_world_hello(
    bytes: &[u8],
    session: u64,
    manifest: &ipp_core::systems::WorldManifest,
) -> Result<Vec<u8>, ProtocolError> {
    let mut reply = crate::contract::accept_hello(bytes, session)?;
    let mut writer = Writer::new(Vec::new());
    writer.world_manifest(&WorldManifest::from_core(manifest))?;
    reply.extend(writer.0);
    Ok(reply)
}

wire_record! {
    pub(super) world_manifest: WorldManifest {
        systems: [list string; 1024], components: [list u16; 1024], operations: world_operations,
    }
}

wire_enum! {
    pub(super) world_selector: WorldSelector {
        WORLD_SELECTOR_ID => Id(world_id);
        WORLD_SELECTOR_SYMBOL => SymbolicId(string);
    }
}

wire_record! {
    pub(super) world_descriptor: WorldDescriptor {
        id: world_id, metadata: world_metadata,
    }
}

wire_record! {
    pub(super) world_metadata: WorldMetadata { symbolic_id: string, persistent_id: persistent_id }
}

impl Reader<'_> {
    fn world_operations(&mut self) -> Result<Vec<u8>, ProtocolError> {
        let count = self.count(32)?;
        let operations = self.take(count)?;

        if operations.iter().any(|&operation| operation > 13) {
            return Err(ProtocolError::Malformed("World operation"));
        }

        Ok(operations.to_vec())
    }

    fn world_id(&mut self) -> Result<WorldId, ProtocolError> {
        Ok(WorldId(self.u64()?))
    }

    fn persistent_id(&mut self) -> Result<WorldPersistentId, ProtocolError> {
        Ok(WorldPersistentId(u128::from_le_bytes(
            self.take(16)?.try_into().expect("fixed u128"),
        )))
    }
}

impl Writer {
    fn world_operations(&mut self, operations: &[u8]) -> Result<(), ProtocolError> {
        self.count(operations.len(), 32)?;
        self.raw(operations)
    }

    fn world_id(&mut self, id: &WorldId) -> Result<(), ProtocolError> {
        self.u64(id.0)
    }

    fn persistent_id(&mut self, id: &WorldPersistentId) -> Result<(), ProtocolError> {
        self.raw(&id.0.to_le_bytes())
    }
}
