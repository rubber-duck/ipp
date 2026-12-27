//! System composition: factory graph validation, World-owned instances, scoped
//! callback contexts, the authoring manifest and
//! persistence hooks.

mod catalog;
mod contexts;
mod factory;
mod manifest;
mod persistence;
mod schedule;
mod system_trait;

pub use catalog::compiled_system_factories;

pub use contexts::{
    SystemAssetContext, SystemCommandContext, SystemCommitContext, SystemDependencyBinding,
    SystemInitContext, SystemLifecycleContext, SystemNumericContext, SystemOperationContext,
    SystemOperationPreparationContext, SystemRuntimeAccess, SystemTeardownContext,
    SystemUpdateContext, SystemWorldView,
};

pub(in crate::world::systems) use factory::system_factory;

pub use manifest::{SystemCapabilities, SystemCapability, WorldManifest, WorldOperation};

pub use persistence::{SystemLoadContext, SystemPersistentState, SystemSaveContext};

pub use schedule::{OperationHook, SystemCommandOutcome, SystemFactories, SystemSchedule};
pub(in crate::world) use schedule::{OperationSchedule, SystemInstance};

pub use system_trait::{
    System, SystemDependency, SystemFactory, SystemId, SystemInitError, SystemScheduleError,
};
