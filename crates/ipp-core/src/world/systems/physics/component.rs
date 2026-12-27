use super::{geometry, joint, soft_body};
use crate::{ComponentValue, EntityId, ErrorReason, components::schema::ComponentLifecycle};
use ipp_schema_derive::{SchemaComponent, SchemaDefault};
use std::sync::Arc;

/// Rapier body configuration and current World-space velocity.
#[repr(C)]
#[derive(Clone, Debug, PartialEq, SchemaComponent, SchemaDefault)]
pub struct PhysicsRigidBody {
    /// Additional physical properties.
    pub options: Arc<str>,
    /// Dynamic, fixed, position-kinematic or velocity-kinematic.
    pub kind: u32,
    /// Linear velocity in metres per second.
    pub vx: f32,
    /// Linear Y velocity.
    pub vy: f32,
    /// Linear Z velocity.
    pub vz: f32,
    /// Angular X velocity in radians per second.
    pub wx: f32,
    /// Angular Y velocity.
    pub wy: f32,
    /// Angular Z velocity.
    pub wz: f32,
    /// Linear damping.
    pub linear_damping: f32,
    /// Angular damping.
    pub angular_damping: f32,
    /// Multiplier of World gravity.
    #[default_value(1.0)]
    pub gravity_scale: f32,
    /// Enable continuous collision detection.
    pub ccd: bool,
}

impl ComponentLifecycle for PhysicsRigidBody {
    fn required_components() -> &'static [u16] {
        &[ComponentValue::TRANSFORM]
    }

    fn validate(&self) -> Result<(), ErrorReason> {
        super::body_settings::options::<super::body_settings::BodySettings>(&self.options)?
            .validate()?;
        geometry::require(
            self.kind < 4
                && [
                    self.vx,
                    self.vy,
                    self.vz,
                    self.wx,
                    self.wy,
                    self.wz,
                    self.linear_damping,
                    self.angular_damping,
                    self.gravity_scale,
                ]
                .iter()
                .all(|v| v.is_finite())
                && self.linear_damping >= 0.
                && self.angular_damping >= 0.,
        )
    }
}

/// Shape on this entity's body or an explicitly referenced body.
#[repr(C)]
#[derive(Clone, Debug, PartialEq, SchemaComponent, SchemaDefault)]
pub struct PhysicsCollider {
    /// Material, solver filtering and mass overrides.
    pub options: Arc<str>,
    /// A collider without a rigid-body parent, with its pose in World space.
    pub standalone: bool,
    /// Zero selects this entity.
    #[default_value(EntityId::from_bits(0))]
    pub body: EntityId,
    /// Typed geometry descriptor encoded by the scene SDK.
    #[default_value(r#"{"kind":"ball","radius":0.5}"#.into())]
    pub shape: Arc<str>,
    /// Body-local centre and orientation.
    pub x: f32,
    /// Body-local Y.
    pub y: f32,
    /// Body-local Z.
    pub z: f32,
    /// Local quaternion X.
    pub qx: f32,
    /// Local quaternion Y.
    pub qy: f32,
    /// Local quaternion Z.
    pub qz: f32,
    /// Local quaternion W.
    #[default_value(1.0)]
    pub qw: f32,
    /// Compute overlaps without contact response.
    pub sensor: bool,
    /// Publish collision start and stop events for this collider.
    pub events: bool,
    /// Named runtime callback and its construction parameters.
    pub callback: Arc<str>,
    /// Contact force threshold in Newtons; -1 disables force events.
    #[default_value(-1.0)]
    pub contact_force_threshold: f32,
    /// Mass per unit volume.
    #[default_value(1.0)]
    pub density: f32,
    /// Friction coefficient.
    #[default_value(0.5)]
    pub friction: f32,
    /// Restitution coefficient.
    pub restitution: f32,
    /// Collision group membership mask.
    #[default_value(u32::MAX)]
    pub membership: u32,
    /// Accepted collision groups.
    #[default_value(u32::MAX)]
    pub filter: u32,
}

impl ComponentLifecycle for PhysicsCollider {
    fn accepts_null_entity(offset: u32) -> bool {
        offset == std::mem::offset_of!(Self, body) as u32
    }
}

impl PhysicsCollider {
    pub(super) fn build(
        &self,
        id: EntityId,
        extensions: &super::PhysicsExtensions,
    ) -> Result<
        (
            rapier3d::prelude::ColliderBuilder,
            Option<super::ColliderCallback>,
        ),
        ErrorReason,
    > {
        use rapier3d::prelude::*;
        geometry::require(
            [self.density, self.friction, self.restitution]
                .iter()
                .all(|v| v.is_finite() && *v >= 0.),
        )?;
        let threshold = self.contact_force_threshold;
        geometry::require(threshold == -1. || (threshold.is_finite() && threshold >= 0.))?;
        let mut events = ActiveEvents::empty();
        events.set(ActiveEvents::COLLISION_EVENTS, self.events);
        events.set(ActiveEvents::CONTACT_FORCE_EVENTS, threshold >= 0.);
        let callback = extensions.callback(id, &self.callback)?;
        let active = callback.as_ref().map_or(ActiveHooks::empty(), |c| c.active);
        geometry::require(!self.standalone || self.body.to_bits() == 0)?;
        let settings: super::body_settings::ColliderSettings =
            super::body_settings::options(&self.options)?;
        Ok((
            settings.apply(
                ColliderBuilder::new(geometry::shape(&self.shape, extensions)?)
                    .active_hooks(active)
                    .position(geometry::pose(
                        [self.x, self.y, self.z],
                        [self.qx, self.qy, self.qz, self.qw],
                    )?)
                    .sensor(self.sensor)
                    .active_events(events)
                    .contact_force_event_threshold(threshold.max(0.))
                    .density(self.density)
                    .friction(self.friction)
                    .restitution(self.restitution),
                self.membership,
                self.filter,
            )?,
            callback,
        ))
    }
}

/// Constraint between two same-World rigid-body entities.
#[repr(C)]
#[derive(Clone, Debug, PartialEq, SchemaComponent, SchemaDefault)]
pub struct PhysicsJoint {
    /// Piece and cluster selectors for soft body endpoints.
    pub piece1: u32,
    /// First endpoint cluster.
    pub cluster1: u32,
    /// Second endpoint piece.
    pub piece2: u32,
    /// Second endpoint cluster.
    pub cluster2: u32,
    /// Create a kinematic articulation joint.
    pub kinematic: bool,
    /// First endpoint.
    #[default_value(EntityId::from_bits(0))]
    pub body1: EntityId,
    /// Second endpoint.
    #[default_value(EntityId::from_bits(0))]
    pub body2: EntityId,
    /// Use reduced coordinates for an articulated tree.
    pub multibody: bool,
    /// Local joint frames, axis limits and drives.
    #[default_value("{}".into())]
    pub joint: Arc<str>,
}

impl ComponentLifecycle for PhysicsJoint {
    fn accepts_null_entity(_: u32) -> bool {
        true
    }

    fn validate(&self) -> Result<(), ErrorReason> {
        geometry::require(
            (!self.kinematic || self.multibody)
                && (self.body1.to_bits() == 0
                    || self.body1 != self.body2
                    || (self.piece1, self.cluster1) != (self.piece2, self.cluster2)),
        )?;
        let joint = joint::build(&self.joint)?;
        // Rapier reduced coordinates support zero, one or three angular degrees of freedom.
        geometry::require(
            !self.multibody
                || ((joint.locked_axes.bits() >> 3).count_ones() != 1
                    && joint.coupled_axes.is_empty()),
        )
    }
}

/// Deformable particle lattice with explicit World-space rest coordinates.
#[repr(C)]
#[derive(Clone, Debug, PartialEq, SchemaComponent, SchemaDefault)]
pub struct PhysicsSoftBody {
    /// Rest positions, topology, pins and material settings.
    #[default_value(r#"{"vertices":[[0,0,0]]}"#.into())]
    pub lattice: Arc<str>,
    /// Largest absolute permanent length strain across all live pieces.
    pub edge_set: f32,
    /// Largest permanent dihedral angle in radians.
    pub bend_set: f32,
    /// Largest Frobenius norm of the cell plastic stretch minus identity.
    pub cell_set: f32,
}

impl ComponentLifecycle for PhysicsSoftBody {
    fn validate(&self) -> Result<(), ErrorReason> {
        soft_body::build(&self.lattice).map(|_| ())
    }
}

/// Publishes one simulated particle position into a root entity's Transform.
#[repr(C)]
#[derive(Clone, Debug, PartialEq, SchemaComponent, SchemaDefault)]
pub struct PhysicsParticlePoint {
    /// Entity carrying PhysicsSoftBody.
    #[default_value(EntityId::from_bits(0))]
    pub body: EntityId,
    /// Zero-based particle ordinal.
    pub particle: u32,
}

impl ComponentLifecycle for PhysicsParticlePoint {
    fn required_components() -> &'static [u16] {
        &[ComponentValue::TRANSFORM]
    }

    fn accepts_null_entity(_: u32) -> bool {
        true
    }
}
