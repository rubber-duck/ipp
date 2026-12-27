//! Ordered component lifetimes and frame-end field values for exact watches.

use std::{any::Any, collections::BTreeMap};

use super::{System, SystemCommandContext, SystemId, SystemLifecycleContext, SystemUpdateContext};
use crate::{EntityId, ErrorReason};

/// Committed entity transitions; evaluation never produces these observations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityLifecycleKind {
    /// The identity became dead after component cleanup.
    Deleted,
}

/// Committed effective component transitions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentLifecycleKind {
    /// Previously absent effective storage became occupied.
    Inserted,
    /// A different incarnation replaced occupied storage.
    Replaced,
    /// Occupied storage was removed.
    Removed,
}

/// Owned identity data describing an applied effect, independent of wire delivery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LifecycleObservation {
    /// An entity generation was deleted.
    Entity {
        /// World-local generational identity.
        entity: EntityId,
        /// Applied transition.
        kind: EntityLifecycleKind,
    },
    /// An effective component changed after synchronous invalidation completed.
    Component {
        /// Owning World-local identity.
        entity: EntityId,
        /// Compiled component type.
        component: u16,
        /// Applied transition.
        kind: ComponentLifecycleKind,
        /// Previous effective storage identity, absent for insertion.
        previous_incarnation: Option<u64>,
        /// New effective storage identity, absent for removal.
        incarnation: Option<u64>,
    },
}

mod system;
pub use system::{LifecyclePublisherSystem, LifecyclePublisherSystemFactory};

mod membership;
mod output;
mod target_index;
mod targets;
mod value_observation;

mod statistics;
pub use statistics::{LifecycleTargetWork, LifecycleWatchTraffic};

pub use membership::{
    LifecycleMembershipCommand, LifecycleMembershipPrepareError, LifecycleMembershipPrepareFailure,
};
pub use output::{LifecycleWatchDelivery, LifecycleWatchMember, LifecycleWatchOutput};
pub use targets::{
    LifecycleMembershipAction, LifecycleMembershipBaseline, LifecycleMembershipRejection,
    LifecycleMembershipResult, LifecycleTargetLifetime, LifecycleWatchEncoding, LifecycleWatchId,
    LifecycleWatchRecord, LifecycleWatchRecordBody, LifecycleWatchTarget,
};
