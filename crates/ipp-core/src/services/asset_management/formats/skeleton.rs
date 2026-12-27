//! Immutable rig sources and bounded joint-local pose decoding.

use crate::{
    ErrorReason, components::Transform, components::schema::ComponentLifecycle,
    services::asset_management::*,
};

/// Immutable hierarchy and rest-pose resource type.
pub const SKELETON_TYPE: AssetTypeId = AssetTypeId(3);

/// Immutable joint-local pose resource type.
pub const POSE_TYPE: AssetTypeId = AssetTypeId(4);

/// A stable ordinal joint mapping. Parents precede children; roots use None.
#[derive(Clone, Debug, PartialEq)]
pub struct SkeletonJoint {
    /// Parent in this asset's stable joint order.
    pub parent: Option<usize>,
    /// Rest transform relative to the parent (or skeleton for roots).
    pub rest: Transform,
}

/// Validated immutable joint hierarchy and rest pose.
#[derive(Debug)]
pub struct SkeletonAsset {
    joints: Vec<SkeletonJoint>,
}

impl SkeletonAsset {
    /// Stable authored joint order, shared by all instances.
    pub fn joints(&self) -> &[SkeletonJoint] {
        &self.joints
    }

    /// IPPS v1: magic, version/count u32, then parent u32 + ten TRS f32 per joint.
    pub fn decode(bytes: &[u8]) -> Result<Self, ErrorReason> {
        crate::services::asset_management::decode::asset_slice(bytes, Self::decode_reader)
    }
}

/// Reusable joint-local TRS values in the skeleton's stable ordinal mapping.
#[derive(Debug)]
pub struct PoseAsset {
    joints: Vec<Transform>,
}

impl PoseAsset {
    /// Complete local pose. SkeletonJoint count must match its instance's skeleton.
    pub fn joints(&self) -> &[Transform] {
        &self.joints
    }

    /// IPPP v1: magic, version/count u32, then ten TRS f32 per joint.
    pub fn decode(bytes: &[u8]) -> Result<Self, ErrorReason> {
        crate::services::asset_management::decode::asset_slice(bytes, Self::decode_reader)
    }
}

pub(crate) fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("validated extent"),
    )
}

pub(crate) fn transform(bytes: &[u8]) -> Result<Transform, ErrorReason> {
    let [x, y, z, qx, qy, qz, qw, sx, sy, sz] =
        std::array::from_fn(|i| f32::from_bits(u32_at(bytes, i * 4)));
    let value = Transform {
        x,
        y,
        z,
        qx,
        qy,
        qz,
        qw,
        sx,
        sy,
        sz,
    };
    value.validate().map_err(|_| ErrorReason::InvalidAsset)?;
    crate::math::model_matrix(&value).map_err(|_| ErrorReason::InvalidAsset)?;
    Ok(value)
}

macro_rules! source_asset {
    ($asset:ty, $field:ident, $loader:ident) => {
        impl Asset for $asset {
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }

            fn decoded(&self) -> &dyn std::any::Any {
                self
            }

            fn resident_bytes(&self) -> usize {
                std::mem::size_of_val(self.$field.as_slice())
            }
        }

        /// Construct a CPU decoder without graphics allocation.
        pub fn $loader() -> impl AssetLoader<Data = $asset> {
            AsyncAssetLoader::decode(|mut reader| async move {
                <$asset>::decode_reader(&mut *reader).await
            })
        }
    };
}

source_asset!(SkeletonAsset, joints, skeleton_asset_loader);
source_asset!(PoseAsset, joints, pose_asset_loader);

pub(crate) use source_asset;

pub(crate) fn encode_transform(bytes: &mut Vec<u8>, joint: &Transform) {
    for v in [
        joint.x, joint.y, joint.z, joint.qx, joint.qy, joint.qz, joint.qw, joint.sx, joint.sy,
        joint.sz,
    ] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
}

impl AssetEncoder for SkeletonAsset {
    fn encode_asset(&self, max_bytes: usize) -> Result<Vec<u8>, String> {
        let length = self
            .joints
            .len()
            .checked_mul(44)
            .and_then(|n| n.checked_add(12))
            .ok_or("Skeleton output size overflow")?;
        if length > max_bytes {
            return Err("Skeleton output byte budget exhausted".into());
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(length)
            .map_err(|error| error.to_string())?;
        bytes.extend_from_slice(b"IPPS");
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(self.joints.len() as u32).to_le_bytes());
        for joint in &self.joints {
            bytes.extend_from_slice(
                &joint
                    .parent
                    .map_or(u32::MAX, |index| index as u32)
                    .to_le_bytes(),
            );
            encode_transform(&mut bytes, &joint.rest);
        }
        Ok(bytes)
    }
}

impl AssetEncoder for PoseAsset {
    fn encode_asset(&self, max_bytes: usize) -> Result<Vec<u8>, String> {
        let length = self
            .joints
            .len()
            .checked_mul(40)
            .and_then(|n| n.checked_add(12))
            .ok_or("Pose output size overflow")?;
        if length > max_bytes {
            return Err("Pose output byte budget exhausted".into());
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(length)
            .map_err(|error| error.to_string())?;
        bytes.extend_from_slice(b"IPPP");
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(self.joints.len() as u32).to_le_bytes());
        for joint in &self.joints {
            encode_transform(&mut bytes, joint);
        }
        Ok(bytes)
    }
}

pub(crate) async fn read_header(
    input: &mut decode::AssetReader<'_>,
    magic: &[u8; 4],
) -> Result<usize, String> {
    if &input.array::<4>().await? != magic || input.u32().await? != 1 {
        return Err("Invalid rig header".into());
    }
    let count = input.u32().await? as usize;
    if count == 0 {
        return Err("Invalid rig joint count".into());
    }
    Ok(count)
}

impl SkeletonAsset {
    /// Decode bounded joint records without retaining their source encoding.
    pub async fn decode_reader(reader: &mut dyn IoReader) -> Result<Self, String> {
        let mut input = decode::AssetReader::new(reader);
        let count = read_header(&mut input, b"IPPS").await?;
        let mut joints = Vec::new();
        for index in 0..count {
            let record = input.array::<44>().await?;
            let parent = u32_at(&record, 0);
            let parent = if parent == u32::MAX {
                None
            } else if (parent as usize) < index {
                Some(parent as usize)
            } else {
                return Err("Invalid skeleton parent".into());
            };
            decode::push(
                &mut joints,
                SkeletonJoint {
                    parent,
                    rest: transform(&record[4..]).map_err(|error| error.to_string())?,
                },
            )?;
        }
        input.finish().await?;
        Ok(Self {
            joints,
        })
    }
}

impl PoseAsset {
    /// Decode bounded joint-local transforms through the common rig validator.
    pub async fn decode_reader(reader: &mut dyn IoReader) -> Result<Self, String> {
        let mut input = decode::AssetReader::new(reader);
        let count = read_header(&mut input, b"IPPP").await?;
        let mut joints = Vec::new();
        for _ in 0..count {
            decode::push(
                &mut joints,
                transform(&input.array::<40>().await?).map_err(|error| error.to_string())?,
            )?;
        }
        input.finish().await?;
        Ok(Self {
            joints,
        })
    }
}
