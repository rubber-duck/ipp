use super::payload::{schema, text, write_schema};
use super::*;
use crate::codec::{ProtocolError, Reader, Writer};
use crate::contract::wire_manifest::*;
use ipp_core::services::data::{DataSchema, DataSourceKind};

/// Source operations scoped to a physical Host connection.
#[derive(Debug)]
pub enum DatasetOperation<'a> {
    /// Create one fixed-schema source under a literal Host-wide name.
    Create {
        /// Literal Host-wide source name.
        name: String,
        /// Fixed source behavior.
        kind: DataSourceKind,
        /// Raw core columns.
        schema: DataSchema,
    },
    /// Reserve assembly and one eventual outcome before any bytes are accepted.
    Begin {
        /// Connection-owned source incarnation.
        producer: u64,
        /// Exact encoded update byte count.
        length: u64,
    },
    /// Ordered finite-transfer continuation; credit is separate from the update outcome.
    Chunk {
        /// Begin request identity.
        transfer: u64,
        /// Expected contiguous byte offset, or source row position for reads.
        offset: u64,
        /// Transient encoded update chunk.
        bytes: &'a [u8],
    },
    /// Complete one update, applying ordered deltas through DataService.
    Finish {
        /// Begin request identity.
        transfer: u64,
    },
    /// Cancel an incomplete update without mutation.
    Cancel {
        /// Begin request identity.
        transfer: u64,
    },
    /// Detach this connection's producer, preserving consumer-owned source lifetime.
    Release {
        /// Connection-owned source incarnation.
        producer: u64,
    },
    /// Explicitly destroy this producer's incarnation.
    Destroy {
        /// Connection-owned source incarnation.
        producer: u64,
    },
    /// Read an independent typed observation without demand or clock effects.
    Read {
        /// Literal Host-wide source name.
        name: String,
        /// Optional exact source incarnation fence.
        incarnation: Option<u64>,
        /// Expected contiguous byte offset, or source row position for reads.
        offset: u64,
        /// Maximum rows in this independent page.
        limit: u32,
    },
    /// Observe one completed entity-local binding through an attached World session.
    BindingView {
        /// Session must belong to this physical connection.
        session: u64,
        /// Exact generational entity identity.
        entity: u64,
        /// Positional page offset.
        offset: u64,
        /// Requested bounded row count.
        limit: u32,
    },
    /// Observe one expression driver without evaluating it.
    DriverStatus {
        /// Session must belong to this physical connection.
        session: u64,
        /// Exact generational entity identity.
        entity: u64,
    },
}

/// Monotonically correlated lane request, fenced to a Host connection.
pub struct DatasetRequest<'a> {
    /// Nonzero lane request identity.
    pub id: u64,
    /// Operation with transient chunk borrow.
    pub operation: DatasetOperation<'a>,
}

wire_enum! {
    dataset_operation: DatasetOperation<'wire> {
        DATASET_REQUEST_CREATE => Create {
            name: dataset_name, kind: dataset_kind, schema: [schema, write_schema],
        };
        DATASET_REQUEST_BEGIN => Begin { producer: u64, length: u64 };
        DATASET_REQUEST_CHUNK => Chunk { transfer: u64, offset: u64, bytes: dataset_chunk };
        DATASET_REQUEST_FINISH => Finish { transfer: u64 };
        DATASET_REQUEST_CANCEL => Cancel { transfer: u64 };
        DATASET_REQUEST_RELEASE => Release { producer: u64 };
        DATASET_REQUEST_DESTROY => Destroy { producer: u64 };
        DATASET_REQUEST_READ => Read {
            name: dataset_name, incarnation: dataset_incarnation, offset: u64, limit: u32,
        };
        DATASET_REQUEST_BINDING_VIEW => BindingView { session: u64, entity: u64, offset: u64, limit: u32 };
        DATASET_REQUEST_DRIVER_STATUS => DriverStatus { session: u64, entity: u64 };
    }
}

impl<'a> Reader<'a> {
    fn dataset_name(&mut self) -> Result<String, ProtocolError> {
        text(self, NAME_BYTES)
    }

    fn dataset_incarnation(&mut self) -> Result<Option<u64>, ProtocolError> {
        let value = self.u64()?;
        Ok((value != 0).then_some(value))
    }

    fn dataset_chunk(&mut self) -> Result<&'a [u8], ProtocolError> {
        let length = self.count(CHUNK_BYTES)?;
        self.take(length)
    }
}

impl Writer {
    fn dataset_name(&mut self, name: &str) -> Result<(), ProtocolError> {
        self.string(name)
    }

    fn dataset_incarnation(&mut self, incarnation: &Option<u64>) -> Result<(), ProtocolError> {
        self.u64(incarnation.unwrap_or(0))
    }

    fn dataset_chunk(&mut self, bytes: &[u8]) -> Result<(), ProtocolError> {
        self.count(bytes.len(), CHUNK_BYTES)?;
        self.raw(bytes)
    }
}

/// Decode bounded dataset framing independently of World sessions.
pub fn decode(bytes: &[u8], connection: u64) -> Result<DatasetRequest<'_>, ProtocolError> {
    if bytes.len() > FRAME_BYTES {
        return Err(ProtocolError::Limit("dataset frame"));
    }
    let mut reader = Reader {
        bytes,
        at: 0,
    };
    if reader.take(4)? != REQUEST_MAGIC || reader.u64()? != connection {
        return Err(ProtocolError::SessionMismatch);
    }
    let id = reader.u64()?;
    if id == 0 {
        return Err(ProtocolError::Malformed("dataset request identity"));
    }
    let operation = reader.dataset_operation()?;

    if reader.at != bytes.len() {
        return Err(ProtocolError::Malformed("dataset request trailing bytes"));
    }
    Ok(DatasetRequest {
        id,
        operation,
    })
}

/// Encode a dataset request for maintained transport fixtures and adapters.
pub fn encode_request(
    connection: u64,
    id: u64,
    operation: &DatasetOperation<'_>,
) -> Result<Vec<u8>, ProtocolError> {
    let mut writer = Writer::new(Vec::new());
    writer.raw(REQUEST_MAGIC)?;
    writer.u64(connection)?;
    writer.u64(id)?;
    writer.dataset_operation(operation)?;

    if writer.0.len() > FRAME_BYTES {
        return Err(ProtocolError::Limit("dataset frame"));
    }
    Ok(writer.0)
}
