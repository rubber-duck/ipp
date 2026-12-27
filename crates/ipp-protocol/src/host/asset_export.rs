//! Narrow connection authority and explicit original/semantic asset reads.

use crate::{
    ProtocolError,
    bulk_read::BulkReadDescriptor,
    codec::{Reader, Writer},
    contract::wire_manifest::*,
};
use ipp_core::services::asset_management::{AssetSource, AssetTypeId, export::AssetExportFormat};

/// Opaque authority issued by one Host to one physical connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssetReadCapability {
    /// Owning connection, never transferable by copying the token.
    pub connection: u64,
    /// Exact Host grant incarnation.
    pub grant: u64,
}

/// Requested data owner; formats never implicitly select another representation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetReadRepresentation {
    /// Exact authorized immutable source bytes, independently of decoding.
    Original,
    /// Complete retained semantic CPU payload.
    Cpu,
    /// Renderer-owned working GPU representation.
    Gpu,
}

/// Explicit allowed supported combinations for one typed immutable source.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetReadAccess {
    /// Whether original encoded input is allowed.
    pub original: bool,
    /// Versioned semantic CPU encodings the caller may request.
    pub cpu: Vec<AssetExportFormat>,
    /// Versioned semantic GPU encodings the caller may request.
    pub gpu: Vec<AssetExportFormat>,
}

impl AssetReadAccess {
    /// Permission check; a working payload may still be unavailable.
    pub fn allows(
        &self,
        representation: AssetReadRepresentation,
        format: Option<AssetExportFormat>,
    ) -> bool {
        match (representation, format) {
            (AssetReadRepresentation::Original, None) => self.original,
            (AssetReadRepresentation::Cpu, Some(format)) => self.cpu.contains(&format),
            (AssetReadRepresentation::Gpu, Some(format)) => self.gpu.contains(&format),
            _ => false,
        }
    }
}

/// Control operations carry only authority and references, never encoded asset bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetExportRequest {
    /// Resolve an existing own/shared grant or an explicitly public Host policy entry.
    /// A source URI by itself never creates authority.
    Find(AssetSource),
    /// Open one exact authorized source or privately encode one working representation.
    Read {
        /// Grant issued for this connection and source lifetime.
        capability: AssetReadCapability,
        /// Explicit requested representation.
        representation: AssetReadRepresentation,
        /// None only for original input; otherwise one versioned semantic encoding.
        format: Option<AssetExportFormat>,
    },
    /// Revoke this connection's grant and its future reads/unfinished exports.
    Revoke(AssetReadCapability),
}

/// Successful control reply; byte delivery proceeds through ordinary bulk read leases.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetExportResponse {
    /// Existing connection authority and its supported allowed representations.
    Capability {
        /// Exact grant, independent of producer ownership and unused cache demand.
        capability: AssetReadCapability,
        /// Public immutable typed source identity, never the internal routing name.
        source: AssetSource,
        /// Explicit allowed supported combinations.
        access: AssetReadAccess,
    },
    /// Complete detached semantic output, or an original exact source reader lease.
    Read {
        /// Connection-scoped delivery lease.
        read: BulkReadDescriptor,
        /// Representation actually requested and produced.
        representation: AssetReadRepresentation,
        /// Versioned semantic encoding, absent for original input.
        format: Option<AssetExportFormat>,
    },
    /// Grant revocation committed.
    Revoked,
}

wire_enum! {
    asset_representation: AssetReadRepresentation {
        ASSET_REPRESENTATION_ORIGINAL => Original;
        ASSET_REPRESENTATION_CPU => Cpu;
        ASSET_REPRESENTATION_GPU => Gpu;
    }
}

wire_enum! {
    asset_format: AssetExportFormat {
        ASSET_FORMAT_MESH_V3 => MeshV3;
        ASSET_FORMAT_TEXTURE_V3 => TextureV3;
        ASSET_FORMAT_SKELETON_V1 => SkeletonV1;
        ASSET_FORMAT_POSE_V1 => PoseV1;
        ASSET_FORMAT_SKIN_V1 => SkinV1;
        ASSET_FORMAT_SHADER_V3 => ShaderV3;
        ASSET_FORMAT_ANIMATION_V4 => AnimationV4;
        ASSET_FORMAT_GEOMETRY_V1 => GeometryV1;
        ASSET_FORMAT_PARTICLE_CACHE_V1 => ParticleCacheV1;
        ASSET_FORMAT_EXPRESSION_V1 => ExpressionV1;
    }
}

wire_record! {
    asset_capability: AssetReadCapability { connection: u64, grant: u64 }
    check validate_capability;
}

fn validate_capability(value: &AssetReadCapability) -> Result<(), ProtocolError> {
    if value.connection == 0 || value.grant == 0 {
        return Err(ProtocolError::InvalidReference);
    }

    Ok(())
}

wire_record! {
    asset_export_source: AssetSource { kind: asset_type, uri: text, variant: u32 }
    check validate_source;
}

fn validate_source(value: &AssetSource) -> Result<(), ProtocolError> {
    if value.kind.0 == 0 || value.uri.is_empty() {
        return Err(ProtocolError::InvalidReference);
    }

    Ok(())
}

impl Reader<'_> {
    fn asset_type(&mut self) -> Result<AssetTypeId, ProtocolError> {
        Ok(AssetTypeId(self.u16()?))
    }
}

impl Writer {
    fn asset_type(&mut self, kind: &AssetTypeId) -> Result<(), ProtocolError> {
        self.u16(kind.0)
    }
}

wire_record! {
    asset_read_access: AssetReadAccess {
        original: boolean, cpu: [list asset_format; 10], gpu: [list asset_format; 10],
    }
}

wire_record! {
    asset_read: BulkReadDescriptor { reference: bulk_reference, length: [option u64] }
}

wire_enum! {
    pub(crate) asset_export_request: AssetExportRequest {
        ASSET_EXPORT_FIND => Find(asset_export_source);
        ASSET_EXPORT_READ => Read {
            capability: asset_capability, representation: asset_representation, format: [option asset_format],
        };
        ASSET_EXPORT_REVOKE => Revoke(asset_capability);
    }
    check validate_request;
}

wire_enum! {
    pub(crate) asset_export_response: AssetExportResponse {
        ASSET_EXPORT_CAPABILITY => Capability {
            capability: asset_capability, source: asset_export_source, access: asset_read_access,
        };
        ASSET_EXPORT_OPENED => Read {
            read: asset_read, representation: asset_representation, format: [option asset_format],
        };
        ASSET_EXPORT_REVOKED => Revoked;
    }
    check validate_response;
}

fn validate_request(value: &AssetExportRequest) -> Result<(), ProtocolError> {
    if let AssetExportRequest::Read {
        representation,
        format,
        ..
    } = value
    {
        validate_format(*representation, *format)?;
    }

    Ok(())
}

fn validate_response(value: &AssetExportResponse) -> Result<(), ProtocolError> {
    if let AssetExportResponse::Read {
        read,
        representation,
        format,
    } = value
    {
        if read.reference.connection == 0 || read.reference.read == 0 {
            return Err(ProtocolError::InvalidReference);
        }

        validate_format(*representation, *format)?;
    }

    Ok(())
}

fn validate_format(
    representation: AssetReadRepresentation,
    format: Option<AssetExportFormat>,
) -> Result<(), ProtocolError> {
    if matches!(representation, AssetReadRepresentation::Original) != format.is_none() {
        return Err(ProtocolError::Malformed("asset representation format"));
    }

    Ok(())
}

#[cfg(test)]
#[path = "asset_export_tests.rs"]
mod tests;
