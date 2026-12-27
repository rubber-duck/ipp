//! AssetDependencySystem: factory configuration and exclusively owned per-world state.

use super::AssetDependencySystemState;
use crate::systems::{
    System, SystemDependency, SystemDependencyBinding, SystemId, SystemTeardownContext,
    SystemUpdateContext, animation::AnimationSystem,
};

/// Fresh runtime state owned by one World.
#[derive(Default)]
pub struct AssetDependencySystem {
    pub(in crate::world) state: AssetDependencySystemState,
    animation: Option<SystemDependencyBinding<AnimationSystem>>,
}

impl AssetDependencySystem {
    /// Stable factory and instance identity.
    pub const ID: SystemId = SystemId("ipp.asset-dependencies");
}

/// Reusable factory; it retains no mutable world state.
#[derive(Default)]
pub struct AssetDependencySystemFactory;

crate::systems::composition::system_factory! {
    AssetDependencySystemFactory for AssetDependencySystem {
        dependencies: &[
            SystemDependency::After(AnimationSystem::ID),
            SystemDependency::After(crate::systems::constraints::ConstraintSystem::ID),
        ];

        create(self, context) => AssetDependencySystem {
            state: Default::default(),
            animation: context.optional_dependency(AnimationSystem::ID)?,
        }
    }
}

impl System for AssetDependencySystem {
    fn after_commit(&mut self, context: &mut crate::systems::SystemCommitContext<'_>) {
        if context.changed_components().any(|(_, component)| {
            matches!(
                component,
                crate::ComponentValue::BOUNDING_GEOMETRY
                    | crate::ComponentValue::PICKING_GEOMETRY
                    | crate::ComponentValue::MESH_INSTANCE
                    | crate::ComponentValue::MESH_POSE
                    | crate::ComponentValue::PARTICLE_MESH
            )
        }) {
            self.state.evaluation_meshes_initialized = false;
        }
    }

    fn prepare_frame(
        &mut self,
        context: &mut SystemUpdateContext<'_, '_>,
    ) -> Result<(), crate::ErrorReason> {
        let changes = self.access(&mut context.world).begin_resource_reconcile()?;
        self.state.prepared_changes.extend(changes);
        Ok(())
    }

    fn accept_ingress(&mut self, context: &mut SystemUpdateContext<'_, '_>) {
        self.access(&mut context.world).accept_asset_uploads(0);
    }

    operation_hooks!(After);

    fn after_operation(
        &mut self,
        context: &mut crate::systems::SystemOperationContext<'_>,
    ) -> Result<(), crate::ErrorReason> {
        self.update_authored_demand(context)
    }

    fn load_persistent_state(
        &mut self,
        context: &mut crate::systems::SystemLoadContext<'_, '_>,
        state: Option<&crate::systems::SystemPersistentState>,
    ) -> Result<(), String> {
        if state.is_some() {
            return Err("Asset dependency state is derived from authored components".into());
        }
        self.restore_authored_demand(&mut context.world)
    }

    fn teardown(&mut self, _context: &mut SystemTeardownContext<'_>) {
        self.state = Default::default();
    }

    fn finish_update(
        &mut self,
        context: &mut SystemUpdateContext<'_, '_>,
        report: &mut crate::WorldUpdateReport,
    ) {
        report
            .resource_changes
            .append(&mut self.state.prepared_changes);
        report
            .assets
            .extend(self.access(&mut context.world).take_asset_outcomes());
    }

    fn update(&mut self, context: &mut SystemUpdateContext<'_, '_>) {
        let animation = self
            .animation
            .and_then(|binding| context.dependency(binding));
        if let Some(animation) = animation
            && self.state.animation_demand_revision != Some(animation.state.demand_revision)
        {
            self.state.animation_demand_revision = Some(animation.state.demand_revision);
            let animation_sources: std::collections::BTreeSet<_> =
                animation.state.animation_sources.iter().cloned().collect();
            self.state.changed_sources.extend(
                self.state
                    .animation_sources
                    .symmetric_difference(&animation_sources)
                    .cloned(),
            );
            self.state.animation_sources = animation_sources;
        }
        let world = &*context.world.world;
        let assets = &mut *context.world.asset_acquisition;
        let changes = std::mem::take(&mut self.state.changed_sources)
            .into_iter()
            .map(|source| {
                let retained = self.state.source_users.contains_key(&source)
                    || self.state.animation_sources.contains(&source);
                (source, retained)
            })
            .collect();
        assets.update_user_deltas(world.id, changes);
        if !self.state.evaluation_meshes_initialized {
            let changed = crate::systems::geometry::update_evaluation_mesh_demand(
                world,
                &world.state,
                &mut self.state.evaluation_meshes,
            );
            if changed || !self.state.evaluation_meshes_initialized {
                assets.set_evaluation_meshes(
                    world.id,
                    self.state.evaluation_meshes.keys().cloned().collect(),
                );
                self.state.evaluation_meshes_initialized = true;
            }
        }
        self.state
            .prepared_changes
            .extend(assets.finish_reconcile(world.id));
    }
}
