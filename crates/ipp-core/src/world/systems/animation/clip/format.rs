//! The IPPA v4 clip asset format: canonical encoding, cooperative output encoding
//! that borrows existing immutable typed tracks, and bounded decoding.

use super::track::{
    AnimationClip, AnimationEntityPlacementKey, AnimationInterpolation, AnimationKeyframe,
    AnimationProperty, AnimationSample, AnimationTrack, AnimationTrackData, AnimationTrackTarget,
    AnimationValue,
};
use super::validation::ClipValidation;
use crate::{
    EntityId, ErrorReason,
    components::schema::{FieldKind, FieldValue},
    services::asset_management::*,
};
use std::{any::Any, sync::Arc};

/// Compiled immutable animation format identity.
pub const ANIMATION_TYPE: AssetTypeId = AssetTypeId(10);

impl AnimationClip {
    /// Encode the canonical IPPA v4 typed clip format.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bytes);
        out.extend_from_slice(b"IPPA");
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&self.duration().to_le_bytes());
        out.extend_from_slice(&(self.tracks().len() as u32).to_le_bytes());
        for track in self.tracks() {
            let track = track.interchange();
            out.push(
                if matches!(track.target, AnimationTrackTarget::EntityLink) {
                    3
                } else if matches!(track.target, AnimationTrackTarget::DynamicProperty { .. }) {
                    2
                } else {
                    u8::from(track.target.is_pose())
                },
            );
            match &track.target {
                AnimationTrackTarget::EntityLink => {}
                AnimationTrackTarget::DynamicProperty {
                    component,
                    name,
                } => {
                    out.extend(component.to_le_bytes());
                    out.extend((name.len() as u32).to_le_bytes());
                    out.extend(name.as_bytes());
                }
                AnimationTrackTarget::AnimationProperty(property) => {
                    out.extend_from_slice(&property.component.to_le_bytes());
                    out.push(property.offsets.len() as u8);
                }
                AnimationTrackTarget::Joints(joints) => {
                    out.extend_from_slice(&(joints.len() as u32).to_le_bytes())
                }
            }
            for index in track.target.indices() {
                out.extend_from_slice(&index.to_le_bytes());
            }
            out.extend_from_slice(&(track.keys.len() as u32).to_le_bytes());
            for key in &track.keys {
                out.extend_from_slice(&key.time.to_le_bytes());
                key.value.encode(&mut out);
                match &key.interpolation {
                    AnimationInterpolation::Step => out.push(0),
                    AnimationInterpolation::Linear => out.push(1),
                    AnimationInterpolation::Bezier {
                        time1,
                        value1,
                        time2,
                        value2,
                    } => {
                        out.push(2);
                        out.extend_from_slice(&time1.to_le_bytes());
                        value1.encode(&mut out);
                        out.extend_from_slice(&time2.to_le_bytes());
                        value2.encode(&mut out);
                    }
                }
            }
        }
        out
    }

    /// Decode exact owned data, rejecting unknown tags, trailing bytes and malformed lengths.
    pub fn decode(bytes: &[u8]) -> Result<Self, ErrorReason> {
        crate::services::asset_management::decode::asset_slice(bytes, Self::decode_reader)
    }
}

impl AnimationValue {
    pub(super) fn encoded_bytes(&self) -> usize {
        1 + match self {
            Self::Field(FieldValue::Dynamic(value)) => 4 + value.encode().len(),
            Self::Field(FieldValue::F32(_) | FieldValue::U32(_)) => 4,
            Self::Field(FieldValue::U64(_) | FieldValue::Entity(_)) => 8,
            Self::Field(FieldValue::Bool(_)) => 1,
            Self::Field(FieldValue::String(v)) => 4 + v.len(),
            Self::Field(FieldValue::Bytes(v)) => 4 + v.len(),
            Self::Field(
                FieldValue::Rows(_)
                | FieldValue::Unset
                | FieldValue::World(_)
                | FieldValue::Output(_),
            ) => {
                unreachable!("clip validation rejects row tables and absence")
            }
            Self::Rotation(_) => 16,
            Self::EntityPlacement(_) => 8,
            Self::Pose(pose) => 4 + pose.len() * 40,
        }
    }

    pub(in crate::world::systems::animation) fn encode(&self, out: &mut Vec<u8>) {
        out.push(self.kind());
        match self {
            Self::EntityPlacement(key) => {
                out.extend_from_slice(&key.parent.unwrap_or(u32::MAX).to_le_bytes());
                out.extend_from_slice(&key.before.unwrap_or(u32::MAX).to_le_bytes());
            }
            Self::Field(FieldValue::Dynamic(value)) => {
                let bytes = value.encode();
                out.extend((bytes.len() as u32).to_le_bytes());
                out.extend(bytes);
            }
            Self::Field(FieldValue::F32(v)) => out.extend_from_slice(&v.to_le_bytes()),
            Self::Field(FieldValue::U32(v)) => out.extend_from_slice(&v.to_le_bytes()),
            Self::Field(FieldValue::U64(v)) => out.extend_from_slice(&v.to_le_bytes()),
            Self::Field(FieldValue::Entity(v)) => out.extend_from_slice(&v.to_bits().to_le_bytes()),
            Self::Field(FieldValue::Bool(v)) => out.push(u8::from(*v)),
            Self::Field(FieldValue::String(v)) => {
                out.extend_from_slice(&(v.len() as u32).to_le_bytes());
                out.extend_from_slice(v.as_bytes());
            }
            Self::Field(FieldValue::Bytes(v)) => {
                out.extend_from_slice(&(v.len() as u32).to_le_bytes());
                out.extend_from_slice(v);
            }
            Self::Field(
                FieldValue::Rows(_)
                | FieldValue::Unset
                | FieldValue::World(_)
                | FieldValue::Output(_),
            ) => {
                unreachable!("clip validation rejects row tables and absence")
            }
            Self::Pose(pose) => {
                out.extend_from_slice(&(pose.len() as u32).to_le_bytes());
                for joint in pose {
                    crate::services::asset_management::formats::skeleton::encode_transform(
                        out, joint,
                    );
                }
            }
            Self::Rotation(q) => {
                for v in q {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
    }
}

impl AnimationClip {
    pub(crate) async fn encode_output(
        &self,
        output: &mut export::AssetOutput,
    ) -> Result<(), String> {
        output.write(b"IPPA\x04\0\0\0").await?;
        output.write(&self.duration().to_le_bytes()).await?;
        output.count(self.tracks().len()).await?;
        for track in self.tracks() {
            let target = track.target();
            output
                .byte(match target {
                    AnimationTrackTarget::EntityLink => 3,
                    AnimationTrackTarget::DynamicProperty {
                        ..
                    } => 2,
                    _ => u8::from(target.is_pose()),
                })
                .await?;
            match target {
                AnimationTrackTarget::EntityLink => {}
                AnimationTrackTarget::DynamicProperty {
                    component,
                    name,
                } => {
                    output.write(&component.to_le_bytes()).await?;
                    output.text(name).await?;
                }
                AnimationTrackTarget::AnimationProperty(property) => {
                    output.write(&property.component.to_le_bytes()).await?;
                    output.byte(property.offsets.len() as u8).await?;
                }
                AnimationTrackTarget::Joints(joints) => output.count(joints.len()).await?,
            }
            for index in target.indices() {
                output.u32(*index).await?;
            }
            track.encode_output(output).await?;
        }
        Ok(())
    }
}

async fn encode_sample<T: AnimationSample>(
    sample: &T,
    output: &mut export::AssetOutput,
) -> Result<(), String> {
    let value = sample as &dyn Any;
    if let Some(bytes) = value.downcast_ref::<Vec<u8>>() {
        output.byte(FieldKind::Bytes as u8).await?;
        output.count(bytes.len()).await?;
        return output.write(bytes).await;
    }
    if let Some(pose) = value.downcast_ref::<Vec<crate::components::Transform>>() {
        output.byte(9).await?;
        output.count(pose.len()).await?;
        for t in pose {
            output
                .floats(&[t.x, t.y, t.z, t.qx, t.qy, t.qz, t.qw, t.sx, t.sy, t.sz])
                .await?;
        }
        return Ok(());
    }
    let value = sample.to_value();
    if let AnimationValue::Field(FieldValue::String(text)) = &value {
        output.byte(FieldKind::String as u8).await?;
        return output.text(text).await;
    }
    // All remaining accepted samples are fixed-size numeric/placement values.
    let mut bytes = Vec::with_capacity(80);
    value.encode(&mut bytes);
    output.write(&bytes).await
}

pub(in crate::world::systems::animation) async fn encode_keys<T: AnimationSample>(
    track: &AnimationTrack<T>,
    output: &mut export::AssetOutput,
) -> Result<(), String> {
    output.count(track.keys.len()).await?;
    for key in &track.keys {
        output.write(&key.time.to_le_bytes()).await?;
        encode_sample(&key.value, output).await?;
        match &key.interpolation {
            AnimationInterpolation::Step => output.byte(0).await?,
            AnimationInterpolation::Linear => output.byte(1).await?,
            AnimationInterpolation::Bezier {
                time1,
                value1,
                time2,
                value2,
            } => {
                output.byte(2).await?;
                output.write(&time1.to_le_bytes()).await?;
                encode_sample(value1, output).await?;
                output.write(&time2.to_le_bytes()).await?;
                encode_sample(value2, output).await?;
            }
        }
    }
    Ok(())
}

impl Asset for AnimationClip {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn decoded(&self) -> &dyn std::any::Any {
        self
    }

    fn resident_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.tracks.capacity() * std::mem::size_of::<std::sync::Arc<dyn AnimationTrackData>>()
            + self
                .tracks
                .iter()
                .map(|track| track.resident_bytes())
                .sum::<usize>()
    }
}

pub(crate) fn animation_asset_loader() -> impl AssetLoader<Data = AnimationClip> {
    AsyncAssetLoader::decode(|mut reader| async move {
        AnimationClip::decode_reader(&mut *reader).await
    })
}

impl crate::services::asset_management::AssetEncoder for AnimationClip {
    fn encode_asset(&self, max_bytes: usize) -> Result<Vec<u8>, String> {
        if self.bytes > max_bytes {
            return Err("Asset output byte budget exhausted".into());
        }
        Ok(self.encode())
    }
}

impl AnimationClip {
    /// Decode targets and keys in order into private semantic storage.
    pub async fn decode_reader(reader: &mut dyn IoReader) -> Result<Self, String> {
        use crate::services::asset_management::decode::{AssetReader, push};
        let mut input = AssetReader::new(reader);
        if input.array::<4>().await? != *b"IPPA" || input.u32().await? != 4 {
            return Err("Invalid animation header".into());
        }
        let duration = input.f64().await?;
        let count = input.u32().await?;
        let mut tracks = Vec::new();
        for _ in 0..count {
            let target = match input.u8().await? {
                3 => AnimationTrackTarget::EntityLink,
                2 => {
                    let component = u16::from_le_bytes(input.array().await?);
                    let length = input.u32().await? as usize;
                    let name = input.text(length).await?;
                    AnimationTrackTarget::DynamicProperty {
                        component,
                        name,
                    }
                }
                0 => {
                    let component = u16::from_le_bytes(input.array().await?);
                    let count = input.u8().await?;
                    if !matches!(count, 1 | 4) {
                        return Err("Invalid animation property width".into());
                    }
                    let mut offsets = Vec::new();
                    for _ in 0..count {
                        offsets.push(input.u32().await?);
                    }
                    AnimationTrackTarget::AnimationProperty(AnimationProperty {
                        component,
                        offsets,
                    })
                }
                1 => {
                    let count = input.u32().await? as usize;
                    if count == 0 {
                        return Err("Invalid animation joint count".into());
                    }
                    let mut joints = Vec::new();
                    for _ in 0..count {
                        push(&mut joints, input.u32().await?)?;
                    }
                    AnimationTrackTarget::Joints(joints)
                }
                _ => return Err("Invalid animation target".into()),
            };
            let count = input.u32().await?;
            let mut keys = Vec::new();
            for _ in 0..count {
                let time = input.f64().await?;
                let value = read_animation_value(&mut input).await?;
                let interpolation = match input.u8().await? {
                    0 => AnimationInterpolation::Step,
                    1 => AnimationInterpolation::Linear,
                    2 => AnimationInterpolation::Bezier {
                        time1: input.f64().await?,
                        value1: read_animation_value(&mut input).await?,
                        time2: input.f64().await?,
                        value2: read_animation_value(&mut input).await?,
                    },
                    _ => return Err("Invalid animation interpolation".into()),
                };
                push(
                    &mut keys,
                    AnimationKeyframe {
                        time,
                        value,
                        interpolation,
                    },
                )?;
            }
            push(
                &mut tracks,
                AnimationTrack {
                    target,
                    keys,
                },
            )?;
        }
        input.finish().await?;
        let bytes = validate_parsed_tracks(duration, &tracks)
            .await
            .map_err(|error| error.to_string())?;
        let mut owned = Vec::new();
        for track in tracks {
            push(
                &mut owned,
                typed_track_async(track)
                    .await
                    .map_err(|error| error.to_string())?,
            )?;
        }
        Ok(Self {
            duration,
            tracks: owned,
            bytes,
        })
    }
}

async fn read_animation_value(
    input: &mut crate::services::asset_management::decode::AssetReader<'_>,
) -> Result<AnimationValue, String> {
    let tag = input.u8().await?;
    let value = match tag {
        11 => {
            let length = input.u32().await? as usize;
            if length == 0 {
                return Err("Empty dynamic animation value".into());
            }
            let tag = input.u8().await?;
            let kind =
                crate::DynamicPropertyKind::from_tag(tag).map_err(|error| format!("{error:?}"))?;
            let dynamic = if kind == crate::DynamicPropertyKind::Asset {
                if length < 7 {
                    return Err("Truncated animated asset value".into());
                }
                let kind = AssetTypeId(u16::from_le_bytes(input.array().await?));
                let variant = input.u32().await?;
                let uri = input.text(length - 7).await?.into();
                crate::DynamicValue::Asset(AssetSource {
                    kind,
                    variant,
                    uri,
                })
            } else {
                if length != kind.byte_len() + 1 {
                    return Err("Invalid dynamic animation length".into());
                }
                let mut bytes = [0; 65];
                bytes[0] = tag;
                input.fill(&mut bytes[1..length]).await?;
                crate::DynamicValue::decode(&bytes[..length])
                    .map_err(|error| format!("{error:?}"))?
            };
            FieldValue::Dynamic(dynamic)
        }
        1 => FieldValue::F32(input.f32().await?),
        2 => FieldValue::Entity(EntityId::from_bits(input.u64().await?)),
        3 => FieldValue::U32(input.u32().await?),
        4 => FieldValue::U64(input.u64().await?),
        5 | 6 => {
            let count = input.u32().await? as usize;
            if tag == 5 {
                FieldValue::String(input.text(count).await?.into())
            } else {
                FieldValue::Bytes(input.bytes(count).await?)
            }
        }
        7 => FieldValue::Bool(match input.u8().await? {
            0 => false,
            1 => true,
            _ => return Err("Invalid animation boolean".into()),
        }),
        8 => return Ok(AnimationValue::Rotation(input.floats().await?)),
        10 => {
            let parent = input.u32().await?;
            let before = input.u32().await?;
            return Ok(AnimationValue::EntityPlacement(
                AnimationEntityPlacementKey {
                    parent: (parent != u32::MAX).then_some(parent),
                    before: (before != u32::MAX).then_some(before),
                },
            ));
        }
        9 => {
            let count = input.u32().await? as usize;
            if count == 0 {
                return Err("Invalid animation pose count".into());
            }
            let mut pose = Vec::new();
            for _ in 0..count {
                decode::push(
                    &mut pose,
                    crate::services::asset_management::formats::skeleton::transform(
                        &input.array::<40>().await?,
                    )
                    .map_err(|error| error.to_string())?,
                )?;
            }
            return Ok(AnimationValue::Pose(pose));
        }
        _ => return Err("Invalid animation value".into()),
    };
    Ok(AnimationValue::Field(value))
}

async fn typed_track_async(
    track: AnimationTrack,
) -> Result<Arc<dyn AnimationTrackData>, ErrorReason> {
    async fn convert<T: AnimationSample>(
        track: AnimationTrack,
    ) -> Result<Arc<dyn AnimationTrackData>, ErrorReason> {
        let mut keys = Vec::new();
        let mut budget = crate::services::asset_management::decode::DecodeBudget::default();
        for key in track.keys {
            keys.try_reserve(1).map_err(|_| ErrorReason::Capacity)?;
            keys.push(key.typed()?);
            budget.advance(0).await;
        }
        Ok(Arc::new(AnimationTrack::<T> {
            target: track.target,
            keys,
        }))
    }
    match track
        .keys
        .first()
        .ok_or(ErrorReason::InvalidAsset)?
        .value
        .kind()
    {
        11 => convert::<crate::DynamicValue>(track).await,
        1 => convert::<f32>(track).await,
        2 => convert::<EntityId>(track).await,
        3 => convert::<u32>(track).await,
        4 => convert::<u64>(track).await,
        5 => convert::<Arc<str>>(track).await,
        6 => convert::<Vec<u8>>(track).await,
        7 => convert::<bool>(track).await,
        8 => convert::<[f32; 4]>(track).await,
        10 => convert::<AnimationEntityPlacementKey>(track).await,
        9 => convert::<Vec<crate::components::Transform>>(track).await,
        _ => Err(ErrorReason::InvalidAsset),
    }
}

async fn validate_parsed_tracks(
    duration: f64,
    tracks: &[AnimationTrack],
) -> Result<usize, ErrorReason> {
    let mut budget = crate::services::asset_management::decode::DecodeBudget::default();
    let mut validation = ClipValidation::new(duration, tracks.len())?;

    for track in tracks {
        budget.advance(0).await;
        validation.add_track(track)?;
        for index in 0..track.keys.len() {
            budget.advance(0).await;
            validation.add_key(track, index)?;
        }
    }

    Ok(validation.bytes)
}

#[cfg(test)]
#[path = "format_tests.rs"]
mod format_tests;
