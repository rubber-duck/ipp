//! Immutable geometry definitions and their bounded portable encoding.

use super::{GeometryShape, GeometryShapeTransform};
use crate::{
    ErrorReason, components::Transform, components::schema::ComponentLifecycle,
    services::asset_management::*,
};

/// Immutable geometry resource type, independent of mesh GPU residency.
pub const GEOMETRY_TYPE: AssetTypeId = AssetTypeId(6);

/// Authored shape placement; joint pairs apply only to pill endpoints.
#[derive(Clone, Debug, PartialEq)]
pub struct GeometryShapePart {
    /// Primitive coordinates in the part's local space.
    pub shape: GeometryShape,
    /// Local placement composed with the entity or skeleton placement.
    pub transform: Transform,
    /// SkeletonJoint ordinals whose origins define a pill's central segment.
    pub joints: Option<[u32; 2]>,
}

impl From<GeometryShape> for GeometryShapePart {
    fn from(shape: GeometryShape) -> Self {
        Self {
            shape,
            transform: Transform::default(),
            joints: None,
        }
    }
}

impl GeometryShapePart {
    fn decode(record: &[u8; 80]) -> Result<Self, ErrorReason> {
        let word = |offset| u32::from_le_bytes(record[offset..offset + 4].try_into().unwrap());
        let v: [f64; 7] = std::array::from_fn(|i| f64::from(f32::from_bits(word(4 + i * 4))));
        let shape = match word(0) {
            0 if v[6] == 0.0 => GeometryShape::Box {
                min: [v[0], v[1], v[2]],
                max: [v[3], v[4], v[5]],
            },
            1 if v[4..].iter().all(|&v| v == 0.0) => GeometryShape::Sphere {
                center: [v[0], v[1], v[2]],
                radius: v[3],
            },
            2 => GeometryShape::Pill {
                start: [v[0], v[1], v[2]],
                end: [v[3], v[4], v[5]],
                radius: v[6],
            },
            _ => return Err(ErrorReason::InvalidGeometry),
        };
        let t: [f32; 10] = std::array::from_fn(|i| f32::from_bits(word(32 + i * 4)));
        let joints = [word(72), word(76)];
        let part = Self {
            shape,
            transform: Transform {
                x: t[0],
                y: t[1],
                z: t[2],
                qx: t[3],
                qy: t[4],
                qz: t[5],
                qw: t[6],
                sx: t[7],
                sy: t[8],
                sz: t[9],
            },
            joints: (joints != [u32::MAX; 2]).then_some(joints),
        };
        part.validate()?;
        Ok(part)
    }

    pub(crate) fn validate(&self) -> Result<(), ErrorReason> {
        self.shape.validate()?;
        self.transform.validate()?;
        GeometryShapeTransform::from_matrix(crate::math::model_matrix(&self.transform)?)?;
        if let Some(joints) = self.joints
            && (joints[0] == u32::MAX
                || joints[1] == u32::MAX
                || !matches!(self.shape, GeometryShape::Pill { start, end, .. } if start == [0.0; 3] && end == [0.0; 3]))
        {
            return Err(ErrorReason::InvalidGeometry);
        }
        Ok(())
    }
}

/// Shared definition; one part is basic geometry, several form a compound union.
#[derive(Clone, Debug, PartialEq)]
pub struct GeometryDefinition {
    /// Stable part order is also the picking result's part identity.
    pub parts: Vec<GeometryShapePart>,
}

impl From<GeometryShape> for GeometryDefinition {
    fn from(shape: GeometryShape) -> Self {
        Self {
            parts: vec![shape.into()],
        }
    }
}

impl GeometryDefinition {
    /// IPPG v1: header and fixed 80-byte records; floats are little-endian f32.
    pub fn encode(&self) -> Result<Vec<u8>, ErrorReason> {
        self.validate()?;
        let length = self
            .parts
            .len()
            .checked_mul(80)
            .and_then(|bytes| bytes.checked_add(12))
            .ok_or(ErrorReason::Capacity)?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(length)
            .map_err(|_| ErrorReason::Capacity)?;
        bytes.extend_from_slice(b"IPPG");
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(self.parts.len() as u32).to_le_bytes());
        for part in &self.parts {
            let (tag, values) = match part.shape {
                GeometryShape::Box {
                    min,
                    max,
                } => (0u32, [min[0], min[1], min[2], max[0], max[1], max[2], 0.0]),
                GeometryShape::Sphere {
                    center,
                    radius,
                } => (1, [center[0], center[1], center[2], radius, 0.0, 0.0, 0.0]),
                GeometryShape::Pill {
                    start,
                    end,
                    radius,
                } => (
                    2,
                    [start[0], start[1], start[2], end[0], end[1], end[2], radius],
                ),
            };
            bytes.extend_from_slice(&tag.to_le_bytes());
            for value in values {
                let value = value as f32;
                if !value.is_finite() {
                    return Err(ErrorReason::InvalidGeometry);
                }
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            let t = part.transform;
            for value in [t.x, t.y, t.z, t.qx, t.qy, t.qz, t.qw, t.sx, t.sy, t.sz] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            for joint in part.joints.unwrap_or([u32::MAX; 2]) {
                bytes.extend_from_slice(&joint.to_le_bytes());
            }
        }
        // Validate after f32 conversion too: tiny positive radii may underflow.
        Self::decode(&bytes)?;
        Ok(bytes)
    }

    /// Decode a complete definition; truncated, oversized and invalid parts fail.
    pub fn decode(bytes: &[u8]) -> Result<Self, ErrorReason> {
        let (header, records) = bytes
            .split_first_chunk()
            .ok_or(ErrorReason::InvalidGeometry)?;
        let count = Self::part_count(header)?;
        let (records, tail) = records.as_chunks::<80>();
        if !tail.is_empty() || count != records.len() {
            return Err(ErrorReason::InvalidGeometry);
        }

        let mut parts = Vec::new();
        parts
            .try_reserve_exact(count)
            .map_err(|_| ErrorReason::Capacity)?;
        for record in records {
            parts.push(GeometryShapePart::decode(record)?);
        }
        Ok(Self {
            parts,
        })
    }

    fn part_count(header: &[u8; 12]) -> Result<usize, ErrorReason> {
        let count = u32::from_le_bytes(header[8..].try_into().unwrap());
        if &header[..8] != b"IPPG\x01\0\0\0" || count == 0 {
            return Err(ErrorReason::InvalidGeometry);
        }
        Ok(count as usize)
    }

    /// Check authored values independently of resource or skeleton readiness.
    pub fn validate(&self) -> Result<(), ErrorReason> {
        if self.parts.is_empty() || u32::try_from(self.parts.len()).is_err() {
            return Err(ErrorReason::InvalidGeometry);
        }
        for part in &self.parts {
            part.validate()?;
        }
        Ok(())
    }
}

impl Asset for GeometryDefinition {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn decoded(&self) -> &dyn std::any::Any {
        self
    }

    fn resident_bytes(&self) -> usize {
        std::mem::size_of_val(self.parts.as_slice())
    }
}

pub(crate) fn geometry_asset_loader() -> impl AssetLoader<Data = GeometryDefinition> {
    AsyncAssetLoader::decode(|mut reader| async move {
        GeometryDefinition::decode_reader(&mut *reader).await
    })
}

impl crate::services::asset_management::AssetEncoder for GeometryDefinition {
    fn encode_asset(&self, max_bytes: usize) -> Result<Vec<u8>, String> {
        if 12 + self.parts.len() * 80 > max_bytes {
            return Err("Asset output byte budget exhausted".into());
        }
        self.encode().map_err(|error| error.to_string())
    }
}

impl GeometryDefinition {
    /// Parse fixed shape records into private output, validating each part before retention.
    pub async fn decode_reader(reader: &mut dyn IoReader) -> Result<Self, String> {
        use crate::services::asset_management::decode::{AssetReader, push};
        let mut input = AssetReader::new(reader);
        let count =
            Self::part_count(&input.array().await?).map_err(|_| "Invalid geometry header")?;
        let mut parts = Vec::new();
        for _ in 0..count {
            let part = GeometryShapePart::decode(&input.array().await?)
                .map_err(|error| error.to_string())?;
            push(&mut parts, part)?;
        }
        input.finish().await?;
        Ok(Self {
            parts,
        })
    }
}
