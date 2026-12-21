//! Shared IPPA v4 validation and encoded size accounting. Each step covers
//! one record so streaming callers can yield between tracks and keys.

use super::{AnimationInterpolation, AnimationTrack, AnimationTrackTarget, AnimationValue};
use crate::{ComponentValue, ErrorReason, components::schema::FieldValue};

pub(super) struct ClipValidation {
    duration: f64,
    pub(super) bytes: usize,
}

impl ClipValidation {
    pub(super) fn new(duration: f64, tracks: usize) -> Result<Self, ErrorReason> {
        if !duration.is_finite() || duration <= 0.0 || tracks == 0 || u32::try_from(tracks).is_err()
        {
            return Err(ErrorReason::InvalidAsset);
        }

        Ok(Self {
            duration,
            bytes: 20,
        })
    }

    fn account(&mut self, length: usize) -> Result<(), ErrorReason> {
        self.bytes = self
            .bytes
            .checked_add(length)
            .ok_or(ErrorReason::Capacity)?;
        Ok(())
    }

    pub(super) fn add_track(&mut self, track: &AnimationTrack) -> Result<(), ErrorReason> {
        let first = track.keys.first().ok_or(ErrorReason::InvalidAsset)?;
        if u32::try_from(track.keys.len()).is_err() {
            return Err(ErrorReason::InvalidAsset);
        }

        let bytes = match &track.target {
            AnimationTrackTarget::EntityLink => {
                if !matches!(first.value, AnimationValue::EntityPlacement(_)) {
                    return Err(ErrorReason::InvalidAsset);
                }
                5
            }
            AnimationTrackTarget::DynamicProperty {
                component,
                name,
            } => {
                crate::DynamicProperties::validate_name(name)
                    .map_err(|_| ErrorReason::InvalidAsset)?;
                if !ComponentValue::supports_dynamic_properties(*component)
                    || !matches!(first.value, AnimationValue::Field(FieldValue::Dynamic(_)))
                {
                    return Err(ErrorReason::InvalidAsset);
                }

                u32::try_from(name.len()).map_err(|_| ErrorReason::Capacity)?;
                11usize
                    .checked_add(name.len())
                    .ok_or(ErrorReason::Capacity)?
            }
            AnimationTrackTarget::AnimationProperty(property) => {
                let offsets = &property.offsets;
                if !matches!(offsets.len(), 1 | 4)
                    || matches!(first.value, AnimationValue::Rotation(_)) != (offsets.len() == 4)
                    || matches!(
                        first.value,
                        AnimationValue::Pose(_) | AnimationValue::EntityPlacement(_)
                    )
                {
                    return Err(ErrorReason::InvalidAsset);
                }

                if offsets
                    .iter()
                    .enumerate()
                    .any(|(i, offset)| offsets[..i].contains(offset))
                {
                    return Err(ErrorReason::InvalidAsset);
                }
                8 + offsets.len() * 4
            }
            AnimationTrackTarget::Joints(joints) => {
                if joints.is_empty()
                    || joints.len() > crate::MAX_JOINTS
                    || joints
                        .iter()
                        .any(|&joint| joint as usize >= crate::MAX_JOINTS)
                    || joints.windows(2).any(|pair| pair[0] >= pair[1])
                    || !matches!(first.value, AnimationValue::Pose(_))
                {
                    return Err(ErrorReason::InvalidAsset);
                }
                9 + joints.len() * 4
            }
        };

        self.account(bytes)
    }

    pub(super) fn add_key(
        &mut self,
        track: &AnimationTrack,
        index: usize,
    ) -> Result<(), ErrorReason> {
        let key = &track.keys[index];
        let next = track.keys.get(index + 1);
        if !key.time.is_finite()
            || !(0.0..=self.duration).contains(&key.time)
            || next.is_some_and(|next| key.time >= next.time)
        {
            return Err(ErrorReason::InvalidAsset);
        }

        self.account(9)?;
        self.add_value(track, &key.value)?;

        match &key.interpolation {
            AnimationInterpolation::Step => Ok(()),
            AnimationInterpolation::Linear if next.is_some() && key.value.numeric() => Ok(()),
            AnimationInterpolation::Bezier {
                time1,
                value1,
                time2,
                value2,
            } => {
                let next = next.ok_or(ErrorReason::InvalidAsset)?;
                if !key.value.numeric()
                    || !time1.is_finite()
                    || !time2.is_finite()
                    || !(key.time..=next.time).contains(time1)
                    || !(time1..=&next.time).contains(&time2)
                {
                    return Err(ErrorReason::InvalidAsset);
                }

                self.account(16)?;
                self.add_value(track, value1)?;
                self.add_value(track, value2)
            }
            _ => Err(ErrorReason::InvalidAsset),
        }
    }

    fn add_value(
        &mut self,
        track: &AnimationTrack,
        value: &AnimationValue,
    ) -> Result<(), ErrorReason> {
        // same_type includes the concrete type of dynamic properties. Pose
        // samples and their Bézier controls must also match the joint count.
        if !value.same_type(&track.keys[0].value)
            || matches!((&track.target, value), (AnimationTrackTarget::Joints(joints), AnimationValue::Pose(pose)) if pose.len() != joints.len())
        {
            return Err(ErrorReason::InvalidAsset);
        }

        value.validate()?;
        self.account(value.encoded_bytes())
    }
}
