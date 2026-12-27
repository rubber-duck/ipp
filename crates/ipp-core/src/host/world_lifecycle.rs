//! World creation, naming and destruction, and the Host identity that outlives them.

use super::*;

fn descriptor(id: WorldId, world: &World) -> crate::WorldDescriptor {
    crate::WorldDescriptor {
        id,
        metadata: world.data.metadata.clone(),
    }
}

impl Default for HostRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for HostRuntime {
    fn drop(&mut self) {
        while let Some(id) = self.worlds.keys().next().copied() {
            self.destroy_world(id);
        }
        #[cfg(feature = "instrumentation")]
        crate::profiling::retire_world(self.profile_context);
    }
}

impl HostRuntime {
    /// Construct services without publishing a world.
    pub fn new() -> Self {
        Self::with_physics_extensions(PhysicsExtensions::default())
    }

    /// Configure Rust-side physics callbacks, shapes and query handlers for this Host.
    pub fn with_physics_extensions(extensions: PhysicsExtensions) -> Self {
        Self::from_catalog(SystemFactories::compiled(extensions))
    }

    fn from_catalog(system_factories: SystemFactories) -> Self {
        let mut host = Self {
            #[cfg(feature = "instrumentation")]
            profile_context: 0,
            worlds: BTreeMap::new(),
            next_world: 0,
            identity_namespace: next_host_namespace(),
            system_factories,
            io: crate::services::io::IoService::new(),
            data: crate::services::data::DataService::new(),
            web_content: Default::default(),
            assets: crate::services::asset_management::service::AssetManagementService::new(),
            topology: Default::default(),
            publications: Default::default(),
            frame: 0,
            frame_scratch: Default::default(),
        };
        host.topology.identity = host.publications.identity;
        #[cfg(feature = "instrumentation")]
        {
            host.profile_context = crate::profiling::register_world(host.identity(), 0, 0, 0);
        }
        host.assets.require_lifecycle_barrier();
        host.assets
            .install_io_sources(&mut host.io)
            .expect("private producer source");
        host
    }

    /// Install Host-local task scheduling before any asset acquisition starts.
    pub fn set_asset_load_scheduler(
        &mut self,
        scheduler: std::rc::Rc<dyn crate::services::asset_management::AssetLoadScheduler>,
    ) {
        self.assets.set_load_scheduler(scheduler);
    }

    /// Stable identity of this runtime Host, including while it owns no Worlds.
    /// Matches the Host part of runtime publication and root-binding identities;
    /// it is observational metadata, not authority to construct runtime tokens.
    pub fn identity(&self) -> u64 {
        self.topology.identity
    }

    /// Enter shared Host attribution without assigning work to a World.
    #[cfg(feature = "instrumentation")]
    pub fn profile_scope(&self) -> crate::profiling::ContextScope {
        crate::profiling::ContextScope::new(self.profile_context)
    }

    /// Observe an exact live World's current fault without advancing or flushing anything.
    /// Scheduling admission and completed publication availability remain independent.
    pub fn world_fault(&self, world: WorldRef) -> Result<Option<ErrorReason>, ErrorReason> {
        let current = self
            .worlds
            .get(&world.id())
            .filter(|current| current.runtime_ref() == world)
            .ok_or(ErrorReason::InvalidEntity)?;
        Ok(current.ingress_world_view().fault())
    }

    /// Inject fixtures for core tests and instrumentation probes only.
    #[cfg(any(test, feature = "checked-invariants", feature = "instrumentation"))]
    #[doc(hidden)]
    pub fn with_system_factories(
        factories: Vec<Arc<dyn SystemFactory>>,
    ) -> Result<Self, SystemScheduleError> {
        SystemFactories::new(factories).map(Self::from_catalog)
    }

    /// Whether any World has admitted frame inputs without completing evaluation.
    /// This logical scheduling state is not an active World or service borrow.
    pub fn has_pending_world_updates(&self) -> bool {
        self.worlds.values().any(crate::World::has_prepared_update)
    }

    /// Registered factory order, shared by fresh world instances.
    pub fn system_ids(&self) -> impl ExactSizeIterator<Item = SystemId> + '_ {
        self.system_factories.ids()
    }

    /// Instantiate exactly these registered factories in an automatically named
    /// World; instance ownership is never supplied externally. Publishes only on success.
    pub fn create_world(
        &mut self,
        limits: WorldLimits,
        selected: &[SystemId],
    ) -> Result<WorldId, WorldConstructionError> {
        self.create_world_with_options(
            limits,
            crate::WorldCreateOptions::new(selected.iter().copied()),
        )
    }

    /// Create a named World with its selected Systems,
    /// publishing only on success.
    pub fn create_world_with_options(
        &mut self,
        limits: WorldLimits,
        options: crate::WorldCreateOptions,
    ) -> Result<WorldId, WorldConstructionError> {
        if let Some(canvas) = options.canvas {
            crate::systems::canvas::canvas_state::validate_creation_state(
                canvas,
                &options.selected_systems,
            )
            .map_err(WorldConstructionError::Canvas)?;
        }
        let factories = self
            .system_factories
            .select(&options.selected_systems)
            .map_err(WorldConstructionError::Systems)?;
        let id = self.next_world_id()?;
        let symbolic_id = if options.symbolic_id.is_empty() {
            self.automatic_world_symbol(id)
        } else {
            options.symbolic_id
        };
        self.validate_new_world_symbol(&symbolic_id, None)
            .map_err(WorldConstructionError::Metadata)?;
        let result = World::construct(
            crate::world::WorldConstructionIdentity {
                id,
                #[cfg(feature = "instrumentation")]
                host: self.identity(),
            },
            limits,
            &factories,
            &mut self.assets,
            &mut self.io,
            &mut self.data,
        )
        .map(|mut world| {
            if let Some(canvas) = options.canvas {
                world.seed_canvas_state(canvas);
            }
            world.data.metadata = crate::WorldMetadata {
                symbolic_id,
                persistent_id: crate::WorldPersistentId(
                    (u128::from(self.identity_namespace) << 64) | u128::from(id.0),
                ),
            };
            world
        });
        self.publish_world(id, result)
    }

    pub(super) fn next_world_id(&self) -> Result<WorldId, WorldConstructionError> {
        self.next_world
            .checked_add(1)
            .map(WorldId)
            .ok_or(WorldConstructionError::Limits(ErrorReason::Capacity))
    }

    pub(super) fn publish_world(
        &mut self,
        id: WorldId,
        result: Result<World, WorldConstructionError>,
    ) -> Result<WorldId, WorldConstructionError> {
        match result {
            Ok(mut world) => {
                if world.data.metadata.symbolic_id.is_empty() {
                    world.data.metadata = crate::WorldMetadata {
                        symbolic_id: self.automatic_world_symbol(id),
                        persistent_id: crate::WorldPersistentId(
                            (u128::from(self.identity_namespace) << 64) | u128::from(id.0),
                        ),
                    };
                }
                self.topology.worlds.insert(id, world.runtime_ref());
                self.topology.revision += 1;
                self.worlds.insert(id, world);
                self.next_world = id.0;
                Ok(id)
            }
            Err(error) => {
                self.assets.release_world(id);
                Err(error)
            }
        }
    }

    /// Borrow one world and shared services at a safe operation boundary.
    pub fn world_mut(&mut self, id: WorldId) -> Option<WorldContext<'_>> {
        self.flush_resource_lifecycle();
        let mut context = self.worlds.get_mut(&id)?.context(
            &mut self.assets,
            &mut self.io,
            &mut self.data,
            &mut self.topology,
            &mut self.web_content,
        );
        context.publications = Some(&self.publications);
        Some(context)
    }

    /// Observe the HostRuntime's live world identities in construction order.
    pub fn world_ids(&self) -> impl ExactSizeIterator<Item = WorldId> + '_ {
        self.worlds.keys().copied()
    }

    /// Borrow a published World's immutable selected-system manifest.
    pub fn world_manifest(&self, id: WorldId) -> Option<&crate::systems::WorldManifest> {
        Some(&self.worlds.get(&id)?.data.manifest)
    }

    /// Destroy a world independently of every other world.
    pub fn destroy_world(&mut self, id: WorldId) -> bool {
        let Some(mut world) = self.worlds.remove(&id) else {
            return false;
        };
        self.web_content.invalidate_world(world.runtime_ref());
        self.topology.destroy(id);
        self.publications.latest.remove(&id);
        for entry in self.publications.completed.values_mut() {
            if entry.data.world.id == id {
                entry.available = false;
            }
        }
        self.retire_publications();
        world.teardown(&mut self.assets, &mut self.io, &mut self.data);
        self.assets.release_world(id);
        self.flush_resource_lifecycle();
        true
    }
}

fn next_host_namespace() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl HostRuntime {
    /// Supply platform-generated entropy before creating Worlds. Embedded callers may
    /// choose a durable application namespace; the default is process-local for tests.
    pub fn set_identity_namespace(&mut self, namespace: u64) -> Result<(), String> {
        if namespace == 0 || self.next_world != 0 {
            return Err(
                "Host identity namespace must be nonzero and configured before World creation"
                    .into(),
            );
        }
        self.identity_namespace = namespace;
        Ok(())
    }

    pub(super) fn automatic_world_symbol(&self, id: WorldId) -> String {
        let base = format!("world-{}", id.0);
        let mut name = base.clone();
        let mut suffix = 1u64;
        while self
            .worlds
            .values()
            .any(|world| world.data.metadata.symbolic_id == name)
        {
            name = format!("{base}-{suffix}");
            suffix += 1;
        }
        name
    }

    pub(crate) fn validate_new_world_symbol(
        &self,
        symbol: &str,
        replacing: Option<WorldId>,
    ) -> Result<(), String> {
        crate::world::validate_world_symbolic_id(symbol)?;
        if self
            .worlds
            .iter()
            .any(|(id, world)| Some(*id) != replacing && world.data.metadata.symbolic_id == symbol)
        {
            return Err(format!("World symbolic ID already exists: {symbol}"));
        }
        Ok(())
    }

    /// Discover published Worlds in runtime identity order.
    pub fn list_worlds(&self) -> Vec<crate::WorldDescriptor> {
        self.worlds_after(WorldId(0)).collect()
    }

    /// Visit published Worlds strictly after a cursor, cloning only consumed descriptors.
    pub fn worlds_after(
        &self,
        after: WorldId,
    ) -> impl Iterator<Item = crate::WorldDescriptor> + '_ {
        use std::ops::Bound::{Excluded, Unbounded};

        self.worlds
            .range((Excluded(after), Unbounded))
            .map(|(&id, world)| descriptor(id, world))
    }

    /// Discover a single World without enumerating its peers.
    pub fn world_descriptor(&self, id: WorldId) -> Option<crate::WorldDescriptor> {
        self.worlds.get(&id).map(|world| descriptor(id, world))
    }

    /// Resolve a live World without granting a session access to it.
    pub fn resolve_world(&self, selector: &crate::WorldSelector) -> Option<WorldId> {
        match selector {
            crate::WorldSelector::Id(id) => self.worlds.contains_key(id).then_some(*id),
            crate::WorldSelector::SymbolicId(symbol) => self
                .worlds
                .iter()
                .find(|(_, world)| world.data.metadata.symbolic_id == *symbol)
                .map(|(&id, _)| id),
        }
    }

    /// Rename atomically; runtime identities, attachments and saved identity stay valid.
    pub fn rename_world(&mut self, id: WorldId, symbolic_id: String) -> Result<(), String> {
        if !self.worlds.contains_key(&id) {
            return Err("World does not exist".into());
        }
        self.validate_new_world_symbol(&symbolic_id, Some(id))?;
        self.worlds
            .get_mut(&id)
            .expect("validated World")
            .data
            .metadata
            .symbolic_id = symbolic_id;
        Ok(())
    }
}

#[cfg(test)]
#[path = "world_lifecycle_tests.rs"]
mod tests;
