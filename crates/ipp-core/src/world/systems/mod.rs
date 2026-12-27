//! World-specific evaluation and lifecycle modules.

mod composition;

macro_rules! operation_hooks {
    ($($hook:ident),+ $(,)?) => {
        fn operation_hooks(&self) -> &'static [crate::systems::OperationHook] {
            &[$(crate::systems::OperationHook::$hook),+]
        }
    };
}

pub(crate) use composition::SystemFactories;
pub(in crate::world) use composition::{OperationSchedule, SystemInstance};

pub use composition::{
    OperationHook, System, SystemAssetContext, SystemCapabilities, SystemCapability,
    SystemCommandContext, SystemCommandOutcome, SystemCommitContext, SystemDependency,
    SystemDependencyBinding, SystemFactory, SystemId, SystemInitContext, SystemInitError,
    SystemLifecycleContext, SystemLoadContext, SystemNumericContext, SystemOperationContext,
    SystemOperationPreparationContext, SystemPersistentState, SystemRuntimeAccess,
    SystemSaveContext, SystemSchedule, SystemScheduleError, SystemTeardownContext,
    SystemUpdateContext, SystemWorldView, WorldManifest, WorldOperation, compiled_system_factories,
};

pub mod animation;

pub mod asset_dependencies;

pub mod camera;

pub mod canvas;

pub mod constraints;

pub mod data_bindings;

pub mod geometry;

pub mod gui;

pub mod hierarchy;

pub mod lifecycle_publisher;

pub mod look_at;

pub mod particles;

pub mod physics;

pub mod plot;

pub mod render;

pub mod skeleton;

pub mod skinning;

pub mod surface;

pub mod world_attachment;
