use crate::components::schema::ComponentLifecycle;
use ipp_schema_derive::{SchemaComponent, SchemaDefault};

/// Joint selection interpreted against the entity's effective same-World parent.
#[repr(C)]
#[derive(Clone, Debug, PartialEq, SchemaComponent, SchemaDefault)]
pub struct ParentJoint {
    /// Skeleton-space joint ordinal; u32::MAX uses the parent object frame.
    #[default_value(u32::MAX)]
    pub ordinal: u32,
}

impl ComponentLifecycle for ParentJoint {}

/// Ordinary presentation eligibility inherited through effective entity links.
/// Closing a gate preserves simulation and component lifetimes.
#[repr(C)]
#[derive(Clone, Debug, PartialEq, SchemaComponent, SchemaDefault)]
pub struct PresentationGate {
    /// Whether this entity branch participates in presentation and input.
    #[default_value(true)]
    pub open: bool,
}

impl ComponentLifecycle for PresentationGate {}
