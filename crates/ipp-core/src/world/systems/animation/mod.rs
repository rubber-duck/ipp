//! Typed immutable animation curves and world-owned multi-entity controllers.

mod clip;
mod controller;
mod gui_motion;
mod lifecycle;
mod math;
mod motion;
mod persistence;
mod system;
mod system_state;
mod targets;
mod update;
mod world_api;

pub use motion::{AnimationMotionControl, AnimationMotionMode, AnimationMotionState};

#[cfg(feature = "instrumentation")]
mod sampling_profile;

pub(crate) use clip::animation_asset_loader;
pub use clip::{
    ANIMATION_TYPE, AnimationClip, AnimationEntityPlacementKey, AnimationInterpolation,
    AnimationKeyframe, AnimationProperty, AnimationSample, AnimationTrack, AnimationTrackData,
    AnimationTrackTarget, AnimationValue, IntoAnimationTrack,
};
pub(crate) use math::mix;
pub(crate) use math::normalize;
pub use persistence::{
    AnimationFrozenTransitionValue, AnimationPersistentContribution, AnimationPersistentState,
    AnimationPersistentTransition, AnimationPersistentTransitionSource,
};
pub use system::{AnimationSystem, AnimationSystemFactory};
pub use system_state::{AnimationController, AnimationSystemState};
pub use targets::AnimationDriver;
pub(in crate::world) use update::{AnimationAccess, AnimationReadAccess};

use crate::{EntityId, ErrorReason};

/// Absolute controller-count guard.
pub const MAX_CONTROLLERS: usize = 16_384;

/// World-local controller identity, never recycled during a World's lifetime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AnimationControllerId(u64);

impl AnimationControllerId {
    /// Recover a serialized identity. Zero is rejected by controller operations.
    pub const fn from_bits(bits: u64) -> Self {
        Self(bits)
    }

    /// Persistent world-local identity.
    pub const fn to_bits(self) -> u64 {
        self.0
    }
}

/// Serializable binding of one immutable source track to one entity property.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationDriverDescription<E = EntityId> {
    /// Clip source URI, shared with asset demand rather than copied.
    pub source: std::sync::Arc<str>,
    /// Immutable source variant.
    pub variant: u32,
    /// Stable track index in the clip.
    pub track: u32,
    /// Exact generation once bound, or a reference while submitting a batch.
    pub target: E,
    /// Exact component property coverage or joint ordinals.
    pub property: AnimationTrackTarget,
    /// World-local entities selected by clip-local structural key slots.
    pub entity_bindings: Vec<E>,
    /// Contribution weight in 0..=1.
    pub weight: f32,
    /// Measure contributions from the sample at `reference_time` instead of the
    /// clip's start. Only fields that take contributions accept it.
    pub additive: bool,
    /// Reference time for an additive driver.
    pub reference_time: f32,
    /// Repeat this clip on the controller clock instead of holding its endpoint.
    pub repeat: bool,
}

/// Authored controller parameters. Drivers may span arbitrary entities and clips.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationControllerDescription<E = EntityId> {
    /// Ordered independent target bindings sampled at one shared time.
    pub drivers: Vec<AnimationDriverDescription<E>>,
    /// Finite signed clock multiplier.
    pub speed: f32,
    /// Wrap at the longest selected clip's duration.
    pub looping: bool,
}

/// Curve applied to crossfade progress.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum AnimationTransitionEasing {
    /// Constant-rate crossfade.
    #[default]
    Linear = 0,
    /// Cubic smoothstep with zero slope at both endpoints.
    Smoothstep = 1,
}

/// Initial local time selected for a transition destination.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AnimationTransitionStartTime {
    /// Start at the endpoint selected by the destination speed direction.
    #[default]
    Restart,
    /// Preserve the outgoing controller's local time, clamped to the destination.
    Preserve,
    /// Preserve the outgoing controller's normalized phase.
    MatchPhase,
    /// Start at an exact destination local time.
    Seek(f64),
}

/// Destination and timing policy for an interruptible controller crossfade.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationControllerTransition {
    /// Replacement controller description sampled as the incoming side.
    pub description: AnimationControllerDescription,
    /// Finite nonnegative crossfade duration in Host seconds.
    pub duration: f64,
    /// Crossfade progress curve.
    pub easing: AnimationTransitionEasing,
    /// Destination clock initialization policy.
    pub start_time: AnimationTransitionStartTime,
}

/// Compact observable state for an active controller transition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimationControllerTransitionState {
    /// Total crossfade duration in Host seconds.
    pub duration: f64,
    /// Host time accumulated while the transition was ready and playing.
    pub elapsed: f64,
    /// Crossfade progress curve.
    pub easing: AnimationTransitionEasing,
    /// Whether source readiness currently freezes both clocks and progress.
    pub pending: bool,
}

impl Default for AnimationControllerDescription {
    fn default() -> Self {
        Self {
            drivers: Vec::new(),
            speed: 1.0,
            looping: false,
        }
    }
}

/// Shared clock status of a controller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum AnimationPlaybackStatus {
    /// No contribution; local position is retained.
    #[default]
    Stopped = 0,
    /// Advance when all source bindings are ready.
    Playing = 1,
    /// Hold local time and contribution.
    Paused = 2,
    /// Hold the final sample of a nonlooping controller.
    Completed = 3,
}

/// Ordered controller operation. Only a Host advances World time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnimationPlaybackControl {
    /// Drive sample position with bounded Host-time motion.
    Motion(AnimationMotionControl),
    /// Resume, or replay a completed controller from its directional start.
    Play,
    /// Set a finite signed speed and resume without rewinding an endpoint.
    PlayAtSpeed(f32),
    /// Hold current time and contribution.
    Pause,
    /// Subtract contributions, leave absolute writes and retain local time.
    Stop,
    /// Sample the exact destination without further advancement in this frame.
    Seek(f64),
    /// Start again from the directional start.
    Restart,
}

/// Readable and serializable controller state; no runtime bindings or clip ownership.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationControllerSnapshot {
    /// Persistent world-local identity.
    pub id: AnimationControllerId,
    /// Driver descriptions and clock settings.
    pub description: AnimationControllerDescription,
    /// Current controller status.
    pub state: AnimationPlaybackStatus,
    /// Local time, frozen while sources are pending.
    pub time: f64,
    /// Procedural cursor motion; its position is `time`.
    pub motion: Option<AnimationMotionState>,
    /// Active crossfade state, when this controller is transitioning.
    pub transition: Option<AnimationControllerTransitionState>,
}

/// Observable transition emitted once per actual state or failure change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum AnimationPlaybackEventKind {
    /// Entered playing state.
    Started = 0,
    /// Entered paused state.
    Paused = 1,
    /// Contribution withdrawn.
    Stopped = 2,
    /// Nonlooping endpoint reached.
    Completed = 3,
    /// A bound target or source lifetime ended.
    Invalidated = 4,
    /// A sampled contribution could not activate.
    Failed = 5,
}

/// Compact transition observation without cloning driver descriptions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimationControllerState {
    /// Controller identity.
    pub id: AnimationControllerId,
    /// Current clock status.
    pub state: AnimationPlaybackStatus,
    /// Current local time.
    pub time: f64,
}

/// Runtime transition, separate from correlated command outcomes.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationPlaybackEvent {
    /// Controller and resulting state.
    pub controller: AnimationControllerState,
    /// Actual transition.
    pub kind: AnimationPlaybackEventKind,
    /// Failure or invalidation diagnostic.
    pub reason: Option<ErrorReason>,
}

/// Correlated, FIFO controller mutation at the World mutation boundary.
#[derive(Clone, Debug, PartialEq)]
pub enum AnimationControllerCommand {
    /// Create a stopped controller.
    Create(AnimationControllerDescription),
    /// Atomically replace driver descriptions and settings, retaining status/time.
    Update {
        /// Existing controller identity.
        id: AnimationControllerId,
        /// Replacement settings and drivers.
        description: AnimationControllerDescription,
    },
    /// Crossfade to a replacement description with independent source and destination clocks.
    Transition {
        /// Existing controller identity.
        id: AnimationControllerId,
        /// Destination and crossfade policy.
        transition: AnimationControllerTransition,
    },
    /// Subtract contributions and delete a controller.
    Delete {
        /// Existing controller identity.
        id: AnimationControllerId,
    },
    /// Control one shared clock.
    Control {
        /// Existing controller identity.
        id: AnimationControllerId,
        /// Shared-clock operation.
        control: AnimationPlaybackControl,
    },
}

/// Completion of an ordered controller command.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationControllerOutcome {
    /// Caller correlation value.
    pub request_id: u64,
    /// A fresh identity for Create; None for the other successful commands.
    pub result: Result<Option<AnimationControllerId>, ErrorReason>,
}
