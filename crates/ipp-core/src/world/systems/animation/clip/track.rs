//! Typed keyframe tracks, their sampling, and the validated immutable clip.

use super::validation::ClipValidation;
use crate::systems::animation::{math, targets::pose};
use crate::{
    ComponentValue, EntityId, ErrorReason, components::schema::FieldValue,
    services::asset_management::export,
};
use std::{any::Any, fmt::Debug, sync::Arc};

/// A typed property value, complete xyzw rotation or joint-local pose.
#[derive(Clone, Debug, PartialEq)]
pub enum AnimationValue {
    /// An ordinary exposed field.
    Field(FieldValue),
    /// Complete quaternion, normalized during sampling.
    Rotation([f32; 4]),
    /// Clip-local structural placement; slots resolve per controller.
    EntityPlacement(AnimationEntityPlacementKey),
    /// SkeletonJoint-local TRS samples in the pose track's joint order.
    Pose(Vec<crate::components::Transform>),
}

/// Immutable structural key, independent of World runtime handles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnimationEntityPlacementKey {
    /// Parent slot; absence places the target at the World root.
    pub parent: Option<u32>,
    /// Sibling slot before which to insert; absence appends once per key change.
    pub before: Option<u32>,
}

/// Outgoing interpolation from this key to the next.
#[derive(Clone, Debug, PartialEq)]
pub enum AnimationInterpolation<T = AnimationValue> {
    /// Hold the previous key until the next exact key time.
    Step,
    /// Linear numeric or shortest-arc spherical rotation interpolation.
    Linear,
    /// Cubic curve with absolute local times and typed value handles.
    Bezier {
        /// First control time.
        time1: f64,
        /// First control value.
        value1: T,
        /// Second control time.
        time2: f64,
        /// Second control value.
        value2: T,
    },
}

/// One key in animation-local seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationKeyframe<T = AnimationValue> {
    /// Nonnegative local key time.
    pub time: f64,
    /// Owned typed sample.
    pub value: T,
    /// Outgoing segment; the final key uses Step.
    pub interpolation: AnimationInterpolation<T>,
}

/// Component-local property binding resolved against the player's target.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AnimationProperty {
    /// Compiled target component identity.
    pub component: u16,
    /// One exact exposed field offset, or four xyzw offsets for a rotation.
    pub offsets: Vec<u32>,
}

/// Stable target within the player's target entity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnimationTrackTarget {
    /// Core relationship; key references resolve through the driver's binding table.
    EntityLink,
    /// Named dynamic component property, resolved to its identity when bound.
    DynamicProperty {
        /// Compiled component identity with dynamic-property capability.
        component: u16,
        /// Named property resolved to a lifetime identity during preparation.
        name: String,
    },
    /// Target-generated component field offsets.
    AnimationProperty(AnimationProperty),
    /// Ascending skeleton joint ordinals, independent of CPU field layout.
    Joints(Vec<u32>),
}

impl AnimationTrackTarget {
    /// Target component identity, independent of any World binding.
    pub fn component(&self) -> Option<u16> {
        match self {
            Self::EntityLink => None,
            Self::DynamicProperty {
                component,
                ..
            } => Some(*component),
            Self::AnimationProperty(property) => Some(property.component),
            Self::Joints(_) => Some(ComponentValue::SKELETON),
        }
    }

    pub(crate) fn component_target(&self) -> u16 {
        self.component().expect("component animation target")
    }

    pub(crate) fn property(&self) -> Option<&AnimationProperty> {
        match self {
            Self::EntityLink => None,
            Self::DynamicProperty {
                ..
            } => None,
            Self::AnimationProperty(property) => Some(property),
            Self::Joints(_) => None,
        }
    }

    /// Exact field offsets or ordered joint ordinals.
    pub fn indices(&self) -> &[u32] {
        match self {
            Self::EntityLink => &[],
            Self::DynamicProperty {
                ..
            } => &[],
            Self::AnimationProperty(property) => &property.offsets,
            Self::Joints(joints) => joints,
        }
    }

    pub(crate) fn owned_bytes(&self) -> usize {
        match self {
            Self::EntityLink => 0,
            Self::DynamicProperty {
                name,
                ..
            } => name.capacity(),
            Self::AnimationProperty(property) => property.offsets.capacity() * 4,
            Self::Joints(joints) => joints.capacity() * 4,
        }
    }

    pub(in crate::world::systems::animation) fn is_pose(&self) -> bool {
        match self {
            Self::EntityLink => false,
            Self::DynamicProperty {
                ..
            }
            | Self::AnimationProperty(_) => false,
            Self::Joints(_) => true,
        }
    }
}

/// A reusable typed curve, with optional source property metadata for authoring tools.
/// The target metadata never contains a world entity or a live binding.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationTrack<T = AnimationValue> {
    /// Source property hint retained by the IPPA interchange format.
    pub target: AnimationTrackTarget,
    /// Contiguous, strictly increasing typed keyframes.
    pub keys: Vec<AnimationKeyframe<T>>,
}

/// Concrete values supported by compiled typed animation tracks and drivers.
pub trait AnimationSample: Clone + Debug + PartialEq + Send + Sync + 'static {
    /// Convert a boundary value after checking its exact type.
    fn from_value(value: AnimationValue) -> Result<Self, ErrorReason>;

    /// Convert one temporary value for schema validation or interchange encoding.
    fn to_value(&self) -> AnimationValue {
        self.clone().into_value()
    }

    /// Move one sample across the schema boundary without cloning owned values.
    fn into_value(self) -> AnimationValue;

    /// Owned allocation bytes, measured without constructing a sample.
    fn retained_bytes(&self) -> usize {
        0
    }

    /// Normalize a held sample while cloning its owned data only once.
    fn sampled(&self) -> Self {
        self.clone()
    }

    /// Interpolate one typed sample.
    fn interpolate(a: &Self, b: &Self, weight: f64) -> Self {
        Self::from_value(math::mix(&a.to_value(), &b.to_value(), weight))
            .expect("same typed animation values")
    }

    /// Evaluate a typed cubic segment.
    fn bezier(a: &Self, b: &Self, c: &Self, d: &Self, weight: f64) -> Self {
        Self::from_value(math::bezier_value(
            &a.to_value(),
            &b.to_value(),
            &c.to_value(),
            &d.to_value(),
            weight,
        ))
        .expect("same typed animation values")
    }
}

macro_rules! field_sample {
    ($type:ty, $variant:ident $(, $bytes:expr)?) => {
        impl AnimationSample for $type {
            fn from_value(value: AnimationValue) -> Result<Self, ErrorReason> {
                match value {
                    AnimationValue::Field(FieldValue::$variant(value)) => Ok(value),
                    _ => Err(ErrorReason::InvalidField),
                }
            }

            fn into_value(self) -> AnimationValue {
                AnimationValue::Field(FieldValue::$variant(self))
            }

            $(fn retained_bytes(&self) -> usize { $bytes(self) })?
        }
    };
}

field_sample!(crate::DynamicValue, Dynamic);
impl AnimationSample for f32 {
    fn from_value(value: AnimationValue) -> Result<Self, ErrorReason> {
        match value {
            AnimationValue::Field(FieldValue::F32(value)) => Ok(value),
            _ => Err(ErrorReason::InvalidField),
        }
    }

    fn into_value(self) -> AnimationValue {
        AnimationValue::Field(FieldValue::F32(self))
    }

    fn interpolate(a: &Self, b: &Self, weight: f64) -> Self {
        if weight <= 0.0 {
            return *a;
        }
        if weight >= 1.0 {
            return *b;
        }
        (f64::from(*a) * (1.0 - weight) + f64::from(*b) * weight) as f32
    }
}
field_sample!(u32, U32);
field_sample!(u64, U64);
field_sample!(bool, Bool);
field_sample!(EntityId, Entity);
field_sample!(Arc<str>, String, |value: &Arc<str>| value.len());
field_sample!(Vec<u8>, Bytes, |value: &Vec<u8>| value.capacity());

impl AnimationSample for AnimationEntityPlacementKey {
    fn from_value(value: AnimationValue) -> Result<Self, ErrorReason> {
        match value {
            AnimationValue::EntityPlacement(value) => Ok(value),
            _ => Err(ErrorReason::InvalidField),
        }
    }

    fn into_value(self) -> AnimationValue {
        AnimationValue::EntityPlacement(self)
    }
}

impl AnimationSample for [f32; 4] {
    fn from_value(value: AnimationValue) -> Result<Self, ErrorReason> {
        match value {
            AnimationValue::Rotation(value) => Ok(value),
            _ => Err(ErrorReason::InvalidField),
        }
    }

    fn into_value(self) -> AnimationValue {
        AnimationValue::Rotation(self)
    }

    fn sampled(&self) -> Self {
        math::normalize(*self)
    }

    fn interpolate(a: &Self, b: &Self, weight: f64) -> Self {
        math::slerp(*a, *b, weight)
    }
}

impl AnimationSample for Vec<crate::components::Transform> {
    fn from_value(value: AnimationValue) -> Result<Self, ErrorReason> {
        match value {
            AnimationValue::Pose(value) => Ok(value),
            _ => Err(ErrorReason::InvalidField),
        }
    }

    fn into_value(self) -> AnimationValue {
        AnimationValue::Pose(self)
    }

    fn retained_bytes(&self) -> usize {
        self.capacity() * std::mem::size_of::<crate::components::Transform>()
    }

    fn sampled(&self) -> Self {
        self.iter()
            .map(|joint| {
                let mut joint = *joint;
                [joint.qx, joint.qy, joint.qz, joint.qw] =
                    math::normalize([joint.qx, joint.qy, joint.qz, joint.qw]);
                joint
            })
            .collect()
    }

    fn interpolate(a: &Self, b: &Self, weight: f64) -> Self {
        pose::mix(a, b, weight)
    }
}

/// Erased track boundary. Resident key arrays remain in `AnimationTrack<T>`.
pub trait AnimationTrackData: Any + Debug + Send + Sync {
    /// Typed downcast used once when a driver binds, and checked on resource lookup.
    fn as_any(&self) -> &dyn Any;

    /// Source property metadata; controller drivers supply the actual target.
    fn target(&self) -> &AnimationTrackTarget;

    /// Number of immutable keyframes.
    fn key_count(&self) -> usize;

    /// Exact sample type tag from the interchange format.
    fn value_kind(&self) -> u8;

    /// Sample through an erased inspection boundary.
    fn sample_value(&self, time: f64) -> AnimationValue;

    /// Temporary interchange representation; never retained in the asset.
    fn interchange(&self) -> AnimationTrack;

    /// Encode immutable keys cooperatively without materializing an interchange clone.
    fn encode_output<'a>(
        &'a self,
        output: &'a mut export::AssetOutput,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + 'a>>;

    /// Allocated bytes retained by this concrete track.
    fn resident_bytes(&self) -> usize;
}

/// Driver-owned working set: only the current interpolation segment.
#[derive(Clone, Debug)]
pub(in crate::world::systems::animation) struct AnimationSampleSegment<T> {
    lower: f64,
    upper: f64,
    index: usize,
    key: AnimationKeyframe<T>,
    next: Option<(f64, T)>,
}

impl<T: AnimationSample> AnimationSampleSegment<T> {
    fn sample(&self, time: f64) -> T {
        sample_key(
            &self.key,
            self.next.as_ref().map(|(time, value)| (*time, value)),
            time,
        )
    }
}

fn sample_key<T: AnimationSample>(
    a: &AnimationKeyframe<T>,
    next: Option<(f64, &T)>,
    time: f64,
) -> T {
    let Some((end, b)) = next else {
        return a.value.sampled();
    };
    if time == a.time {
        return a.value.sampled();
    }
    match &a.interpolation {
        AnimationInterpolation::Step => a.value.sampled(),
        AnimationInterpolation::Linear => {
            T::interpolate(&a.value, b, (time - a.time) / (end - a.time))
        }
        AnimationInterpolation::Bezier {
            time1,
            value1,
            time2,
            value2,
        } => {
            let duration = end - a.time;
            let u = math::bezier_parameter(
                (time - a.time) / duration,
                (time1 - a.time) / duration,
                (time2 - a.time) / duration,
            );
            T::bezier(&a.value, value1, value2, b, u)
        }
    }
}

impl<T: AnimationSample> AnimationTrack<T> {
    /// Sample a typed curve, holding endpoints outside the keyed interval.
    pub fn sample(&self, time: f64) -> T {
        let upper = self.keys.partition_point(|key| key.time <= time);
        self.sample_interval(time, upper)
    }

    /// Reuse the last interval for coherent playback; arbitrary seeks retain
    /// logarithmic lookup and identical endpoint/interpolation behavior.
    pub(in crate::world::systems::animation) fn sample_cached(
        &self,
        time: f64,
        cursor: &std::cell::Cell<usize>,
    ) -> T {
        let previous = cursor.get();
        let contains = |upper: usize| {
            upper <= self.keys.len()
                && (upper == 0 || self.keys[upper - 1].time <= time)
                && self.keys.get(upper).is_none_or(|key| time < key.time)
        };
        let upper = if contains(previous) {
            previous
        } else if previous < self.keys.len() && contains(previous + 1) {
            previous + 1
        } else {
            self.keys.partition_point(|key| key.time <= time)
        };
        cursor.set(upper);
        self.sample_interval(time, upper)
    }

    pub(in crate::world::systems::animation) fn sample_segment(
        &self,
        time: f64,
        segment: &mut Option<AnimationSampleSegment<T>>,
    ) -> T {
        if let Some(cached) = segment
            && cached.lower <= time
            && time < cached.upper
        {
            return cached.sample(time);
        }
        let upper = if let Some(cached) = segment
            && cached.index < self.keys.len()
            && cached.upper <= time
            && self
                .keys
                .get(cached.index + 1)
                .is_none_or(|key| time < key.time)
        {
            cached.index + 1
        } else {
            self.keys.partition_point(|key| key.time <= time)
        };
        let key = self.keys[upper.saturating_sub(1)].clone();
        let next = (upper != 0).then(|| self.keys.get(upper)).flatten();
        let cached = AnimationSampleSegment {
            index: upper,
            lower: if upper == 0 {
                f64::NEG_INFINITY
            } else {
                key.time
            },
            upper: self.keys.get(upper).map_or(f64::INFINITY, |key| key.time),
            key,
            next: next.map(|key| (key.time, key.value.clone())),
        };
        let value = cached.sample(time);
        *segment = Some(cached);
        value
    }

    fn sample_interval(&self, time: f64, upper: usize) -> T {
        if upper == 0 {
            return self.keys[0].value.sampled();
        }
        sample_key(
            &self.keys[upper - 1],
            self.keys.get(upper).map(|key| (key.time, &key.value)),
            time,
        )
    }
}

impl<T: AnimationSample> AnimationTrackData for AnimationTrack<T> {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn target(&self) -> &AnimationTrackTarget {
        &self.target
    }

    fn key_count(&self) -> usize {
        self.keys.len()
    }

    fn value_kind(&self) -> u8 {
        self.keys
            .first()
            .map_or(0, |key| key.value.to_value().kind())
    }

    fn sample_value(&self, time: f64) -> AnimationValue {
        self.sample(time).into_value()
    }

    fn encode_output<'a>(
        &'a self,
        output: &'a mut export::AssetOutput,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + 'a>> {
        Box::pin(super::format::encode_keys(self, output))
    }

    fn interchange(&self) -> AnimationTrack {
        AnimationTrack {
            target: self.target.clone(),
            keys: self
                .keys
                .iter()
                .map(|key| AnimationKeyframe {
                    time: key.time,
                    value: key.value.to_value(),
                    interpolation: match &key.interpolation {
                        AnimationInterpolation::Step => AnimationInterpolation::Step,
                        AnimationInterpolation::Linear => AnimationInterpolation::Linear,
                        AnimationInterpolation::Bezier {
                            time1,
                            value1,
                            time2,
                            value2,
                        } => AnimationInterpolation::Bezier {
                            time1: *time1,
                            value1: value1.to_value(),
                            time2: *time2,
                            value2: value2.to_value(),
                        },
                    },
                })
                .collect(),
        }
    }

    fn resident_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.target.owned_bytes()
            + self.keys.capacity() * std::mem::size_of::<AnimationKeyframe<T>>()
            + self
                .keys
                .iter()
                .map(|key| {
                    key.value.retained_bytes()
                        + match &key.interpolation {
                            AnimationInterpolation::Bezier {
                                value1,
                                value2,
                                ..
                            } => value1.retained_bytes() + value2.retained_bytes(),
                            _ => 0,
                        }
                })
                .sum::<usize>()
    }
}

/// Convert typed or interchange tracks into an owned heterogeneous clip.
pub trait IntoAnimationTrack {
    /// Produce a concrete typed track allocation.
    fn into_animation_track(self) -> Result<Box<dyn AnimationTrackData>, ErrorReason>;
}

impl<T: AnimationSample> IntoAnimationTrack for AnimationTrack<T> {
    fn into_animation_track(self) -> Result<Box<dyn AnimationTrackData>, ErrorReason> {
        Ok(Box::new(self))
    }
}

impl IntoAnimationTrack for Box<dyn AnimationTrackData> {
    fn into_animation_track(self) -> Result<Box<dyn AnimationTrackData>, ErrorReason> {
        Ok(self)
    }
}

impl AnimationKeyframe {
    pub(super) fn typed<T: AnimationSample>(self) -> Result<AnimationKeyframe<T>, ErrorReason> {
        let interpolation = match self.interpolation {
            AnimationInterpolation::Step => AnimationInterpolation::Step,
            AnimationInterpolation::Linear => AnimationInterpolation::Linear,
            AnimationInterpolation::Bezier {
                time1,
                value1,
                time2,
                value2,
            } => AnimationInterpolation::Bezier {
                time1,
                value1: T::from_value(value1)?,
                time2,
                value2: T::from_value(value2)?,
            },
        };

        Ok(AnimationKeyframe {
            time: self.time,
            value: T::from_value(self.value)?,
            interpolation,
        })
    }
}

impl AnimationTrack {
    fn typed<T: AnimationSample>(self) -> Result<Box<dyn AnimationTrackData>, ErrorReason> {
        let mut track = AnimationTrack::<T> {
            target: self.target,
            keys: self
                .keys
                .into_iter()
                .map(AnimationKeyframe::typed)
                .collect::<Result<_, ErrorReason>>()?,
        };
        // Collect can reuse the much larger interchange-enum allocation in place.
        // Immutable scalar/rotation tracks must not retain that spare byte capacity.
        track.keys.shrink_to_fit();
        Ok(Box::new(track))
    }
}

impl IntoAnimationTrack for AnimationTrack {
    fn into_animation_track(self) -> Result<Box<dyn AnimationTrackData>, ErrorReason> {
        let kind = self
            .keys
            .first()
            .ok_or(ErrorReason::InvalidAsset)?
            .value
            .kind();
        match kind {
            11 => self.typed::<crate::DynamicValue>(),
            1 => self.typed::<f32>(),
            2 => self.typed::<EntityId>(),
            3 => self.typed::<u32>(),
            4 => self.typed::<u64>(),
            5 => self.typed::<Arc<str>>(),
            6 => self.typed::<Vec<u8>>(),
            7 => self.typed::<bool>(),
            8 => self.typed::<[f32; 4]>(),
            10 => self.typed::<AnimationEntityPlacementKey>(),
            9 => self.typed::<Vec<crate::components::Transform>>(),
            _ => Err(ErrorReason::InvalidAsset),
        }
        .map_err(|_| ErrorReason::InvalidAsset)
    }
}

/// Immutable source payload. Prepared drivers share typed tracks until the source
/// release barrier.
#[derive(Debug)]
pub struct AnimationClip {
    pub(super) duration: f64,
    pub(super) tracks: Vec<std::sync::Arc<dyn AnimationTrackData>>,
    pub(super) bytes: usize,
}

impl PartialEq for AnimationClip {
    fn eq(&self, other: &Self) -> bool {
        self.encode() == other.encode()
    }
}

impl AnimationClip {
    /// Validate and retain an owned keyframe source.
    pub fn new<T: IntoAnimationTrack>(duration: f64, tracks: Vec<T>) -> Result<Self, ErrorReason> {
        let owned_tracks = tracks
            .into_iter()
            .map(IntoAnimationTrack::into_animation_track)
            .collect::<Result<Vec<_>, _>>()?;
        let tracks: Vec<_> = owned_tracks
            .iter()
            .map(|track| track.interchange())
            .collect();

        let mut validation = ClipValidation::new(duration, tracks.len())?;
        for track in &tracks {
            validation.add_track(track)?;
            for index in 0..track.keys.len() {
                validation.add_key(track, index)?;
            }
        }

        Ok(Self {
            duration,
            tracks: owned_tracks.into_iter().map(std::sync::Arc::from).collect(),
            bytes: validation.bytes,
        })
    }

    /// Positive duration in local seconds.
    pub fn duration(&self) -> f64 {
        self.duration
    }

    /// Immutable tracks in authored order; reload never reorders their indices.
    pub fn tracks(&self) -> &[std::sync::Arc<dyn AnimationTrackData>] {
        &self.tracks
    }

    /// Resolve an exact track type through its stable source index.
    pub fn typed_track<T: AnimationSample>(&self, index: usize) -> Option<&AnimationTrack<T>> {
        self.tracks.get(index)?.as_any().downcast_ref()
    }

    pub(in crate::world::systems::animation) fn shared_track<T: AnimationSample>(
        &self,
        index: usize,
    ) -> Option<std::sync::Arc<AnimationTrack<T>>> {
        let track: std::sync::Arc<dyn Any + Send + Sync> = self.tracks.get(index)?.clone();
        track.downcast().ok()
    }

    /// Inspect one sample through the schema boundary.
    pub fn sample(&self, track: usize, time: f64) -> AnimationValue {
        self.tracks[track].sample_value(time)
    }
}

impl AnimationValue {
    pub(crate) fn same_type(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Field(FieldValue::Dynamic(a)), Self::Field(FieldValue::Dynamic(b))) => {
                a.kind() == b.kind()
            }
            _ => self.kind() == other.kind(),
        }
    }

    pub(crate) fn kind(&self) -> u8 {
        match self {
            Self::Field(v) => v.kind() as u8,
            Self::Rotation(_) => 8,
            Self::EntityPlacement(_) => 10,
            Self::Pose(_) => 9,
        }
    }

    pub(crate) fn numeric(&self) -> bool {
        match self {
            Self::Field(FieldValue::Dynamic(value)) => !matches!(
                value,
                crate::DynamicValue::Bool(_) | crate::DynamicValue::Asset(_)
            ),
            _ => matches!(self.kind(), 1 | 3 | 4 | 8 | 9),
        }
    }

    pub(super) fn validate(&self) -> Result<(), ErrorReason> {
        match self {
            // Row tables and absence are never animation keys; their kind tags
            // would also collide with the rotation and pose value tags.
            Self::Field(
                FieldValue::Rows(_)
                | FieldValue::Unset
                | FieldValue::World(_)
                | FieldValue::Output(_),
            ) => Err(ErrorReason::InvalidAsset),
            // Row text is never animated.
            Self::Field(FieldValue::Dynamic(crate::DynamicValue::Text(_))) => {
                Err(ErrorReason::InvalidAsset)
            }
            Self::Field(FieldValue::Dynamic(value)) => {
                value.validate().map_err(|_| ErrorReason::InvalidAsset)
            }
            Self::Field(FieldValue::String(value)) if u32::try_from(value.len()).is_err() => {
                Err(ErrorReason::InvalidAsset)
            }
            Self::Field(FieldValue::Bytes(value)) if u32::try_from(value.len()).is_err() => {
                Err(ErrorReason::InvalidAsset)
            }
            Self::Field(FieldValue::F32(v)) if !v.is_finite() => Err(ErrorReason::InvalidAsset),
            Self::Rotation(q)
                if q.iter().any(|v| !v.is_finite()) || q.iter().all(|v| *v == 0.0) =>
            {
                Err(ErrorReason::InvalidAsset)
            }
            Self::EntityPlacement(key)
                if key.parent == Some(u32::MAX)
                    || key.before == Some(u32::MAX)
                    || (key.parent.is_some() && key.parent == key.before) =>
            {
                Err(ErrorReason::InvalidAsset)
            }
            Self::Pose(joints) => {
                use crate::components::schema::ComponentLifecycle;
                if joints.is_empty() || u32::try_from(joints.len()).is_err() {
                    return Err(ErrorReason::InvalidAsset);
                }
                for joint in joints {
                    joint.validate().map_err(|_| ErrorReason::InvalidAsset)?;
                    crate::math::model_matrix(joint).map_err(|_| ErrorReason::InvalidAsset)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub(crate) fn write(
        &self,
        property: &AnimationProperty,
        component: &mut ComponentValue,
    ) -> Result<(), ErrorReason> {
        #[cfg(feature = "instrumentation")]
        let _allocation_scope = crate::profiling::AllocationScope::new(194, "animation.write");

        let mut write = |offset, value| {
            component
                .set_field(offset, value)
                .map_err(|error| match error {
                    crate::components::schema::FieldError::NonFinite => ErrorReason::InvalidValue,
                    _ => ErrorReason::InvalidField,
                })
        };
        match self {
            Self::EntityPlacement(_) => return Err(ErrorReason::InvalidField),
            Self::Field(value) => {
                if let Some(&offset) = property.offsets.first() {
                    write(offset, value.clone())?;
                }
            }
            Self::Rotation(q) => {
                for (&offset, value) in property.offsets.iter().zip(math::normalize(*q)) {
                    write(offset, FieldValue::F32(value))?;
                }
            }
            Self::Pose(_) => return Err(ErrorReason::InvalidField),
        }
        Ok(())
    }

    pub(crate) fn read(
        property: &AnimationProperty,
        component: &ComponentValue,
    ) -> Result<Self, ErrorReason> {
        #[cfg(feature = "instrumentation")]
        let _allocation_scope = crate::profiling::AllocationScope::new(193, "animation.read");

        Self::read_fields(property, |offset| component.field(offset).ok())
    }

    pub(crate) fn read_fields(
        property: &AnimationProperty,
        mut field: impl FnMut(u32) -> Option<FieldValue>,
    ) -> Result<Self, ErrorReason> {
        if let [offset] = property.offsets.as_slice() {
            // An absent optional row property and a whole row table are not
            // animatable values; their kinds would also collide with pose tags.
            return field(*offset)
                .filter(|value| {
                    !matches!(
                        value,
                        FieldValue::Rows(_)
                            | FieldValue::Unset
                            | FieldValue::World(_)
                            | FieldValue::Output(_)
                    )
                })
                .map(Self::Field)
                .ok_or(ErrorReason::InvalidField);
        }
        use crate::components::Transform;
        if property.component != ComponentValue::TRANSFORM
            || property.offsets
                != [
                    std::mem::offset_of!(Transform, qx) as u32,
                    std::mem::offset_of!(Transform, qy) as u32,
                    std::mem::offset_of!(Transform, qz) as u32,
                    std::mem::offset_of!(Transform, qw) as u32,
                ]
        {
            return Err(ErrorReason::InvalidField);
        }

        let mut q = [0.0; 4];
        for (out, &offset) in q.iter_mut().zip(&property.offsets) {
            let FieldValue::F32(value) = field(offset).ok_or(ErrorReason::InvalidField)? else {
                return Err(ErrorReason::InvalidField);
            };
            *out = value;
        }
        Ok(Self::Rotation(q))
    }
}

#[cfg(test)]
#[path = "sampling_tests.rs"]
mod sampling_tests;
