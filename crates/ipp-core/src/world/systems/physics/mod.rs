//! World-local, Host-clocked Rapier simulation and entity declarations.

/// Maximum fixed substeps per Host frame, also the largest event substep.
pub const MAX_PHYSICS_SUBSTEPS: u8 = 4;

mod body_settings;
mod callbacks;
mod custom_shape;
mod extensions;
mod material_transfer;
mod plasticity;
pub use callbacks::{
    ColliderCallback, PhysicsCallbackKind, PhysicsCallbackSample, PhysicsRuntimeCallback,
    PhysicsStepContext,
};
pub use extensions::{
    PhysicsCallbackFactory, PhysicsExtensions, PhysicsQueryPredicate, PhysicsQueryPredicateFactory,
    PhysicsShapeFactory,
};
mod component;
mod controller_settings;
mod controllers;
mod deformation;
mod events;
mod queries;
pub use controllers::{
    PhysicsCharacterController, PhysicsPoseController, PhysicsVehicleController,
};
pub use deformation::PhysicsSoftSkin;
pub use events::{PhysicsCollision, PhysicsContactForce, PhysicsTopologyEvent};
mod persistence;
mod remeshing;
mod saved_piece;
mod topology;
pub use queries::{MAX_PHYSICS_QUERIES, MAX_PHYSICS_QUERY_HITS, PhysicsQueryHit};
pub use topology::{PhysicsAction, PhysicsActionReceipt};
mod actions;
mod geometry;
mod joint;
mod observations;
mod soft_body;
mod system;
mod system_state;
mod update;
mod world_settings;
mod writeback;

pub use component::{
    PhysicsCollider, PhysicsJoint, PhysicsParticlePoint, PhysicsRigidBody, PhysicsSoftBody,
};
pub use system::{PhysicsSystem, PhysicsSystemFactory};
