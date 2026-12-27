//! Borrowed World access: the Host's exclusive [`WorldContext`], read-only
//! views, and lookup of selected System instances around the current one.

use crate::world::systems::{self, System, SystemInstance, SystemRuntimeAccess};
use crate::world::{WorldEntityState, WorldSimulationState};

pub(in crate::world) struct SystemInstanceAccess<'a> {
    pub operations: &'a systems::OperationSchedule,
    pub before: &'a mut [SystemInstance],
    pub current: Option<systems::SystemId>,
    pub after: &'a mut [SystemInstance],
}

/// Exclusive access to a Host-owned World and temporarily borrowed services.
/// System instances and state remain in their owning World's schedule.
pub struct WorldContext<'a> {
    pub(in crate::world) world: &'a mut WorldSimulationState,
    pub(in crate::world) instances: SystemInstanceAccess<'a>,
    pub(crate) asset_acquisition:
        &'a mut crate::services::asset_management::service::AssetManagementService,
    pub(crate) io: &'a mut crate::services::io::IoService,
    pub(crate) data: &'a mut crate::services::data::DataService,
    pub(crate) web_content: &'a mut crate::services::web_content::WebContentService,
    pub(crate) topology: &'a mut crate::host::attachments::topology::HostTopology,
    pub(crate) frame_context: Option<&'a crate::WorldFrameContext>,
    pub(crate) reference_worlds: Option<crate::host::reference_resolution::ReferenceWorlds<'a>>,
    pub(crate) publications: Option<&'a crate::host::publication::HostPublications>,
    pub(in crate::world) owns_update: bool,
}

impl Drop for WorldContext<'_> {
    fn drop(&mut self) {
        if self.owns_update {
            self.data.end_evaluation();
            self.world.updating = false;
        }
    }
}

impl WorldContext<'_> {
    /// Identity within this Host.
    pub fn id(&self) -> crate::WorldId {
        self.world.id
    }

    /// Stored system order, with no per-frame sorting.
    pub fn system_ids(&self) -> impl Iterator<Item = systems::SystemId> + '_ {
        self.instances
            .before
            .iter()
            .map(|instance| instance.id)
            .chain(self.instances.current)
            .chain(self.instances.after.iter().map(|instance| instance.id))
    }

    /// Selected authoring support without allocating or cloning it.
    pub fn manifest(&self) -> &systems::WorldManifest {
        &self.world.manifest
    }

    pub(in crate::world) fn read(&self) -> WorldReadContext<'_> {
        WorldReadContext {
            world: self.world,
            state: &self.world.state,
        }
    }
}

pub(in crate::world) struct WorldReadContext<'a> {
    pub world: &'a WorldSimulationState,
    pub state: &'a WorldEntityState,
}

impl WorldContext<'_> {
    /// Borrow one concrete implementation and a generic ECS/service context.
    pub fn with_system<T: systems::System, R>(
        &mut self,
        id: systems::SystemId,
        operation: impl FnOnce(&mut T, &mut systems::SystemRuntimeAccess<'_>) -> R,
    ) -> Option<R> {
        self.with_system_dyn(id, |system, mut world| {
            let any: &mut dyn std::any::Any = system;
            Some(operation(any.downcast_mut::<T>()?, &mut world))
        })?
    }

    /// Read an explicitly selected implementation without collecting or cloning dependencies.
    pub fn system<T: systems::System>(&self, id: systems::SystemId) -> Option<&T> {
        let instance = self
            .instances
            .before
            .iter()
            .chain(self.instances.after.iter())
            .find(|instance| instance.id == id)?;
        let any: &dyn std::any::Any = instance.system.as_ref();
        any.downcast_ref()
    }
}

impl WorldContext<'_> {
    pub(in crate::world) fn runtime_access(&mut self) -> SystemRuntimeAccess<'_> {
        SystemRuntimeAccess {
            world: self.world,
            instances: SystemInstanceAccess {
                operations: self.instances.operations,
                before: self.instances.before,
                current: self.instances.current,
                after: self.instances.after,
            },
            asset_acquisition: self.asset_acquisition,
            data: self.data,
            web_content: self.web_content,
            topology: self.topology,
            frame_context: self.frame_context,
            reference_worlds: self.reference_worlds.as_ref(),
        }
    }

    pub(in crate::world) fn with_system_dyn<R>(
        &mut self,
        id: systems::SystemId,
        operation: impl FnOnce(&mut dyn System, SystemRuntimeAccess<'_>) -> R,
    ) -> Option<R> {
        let index = self
            .instances
            .before
            .iter()
            .position(|instance| instance.id == id)?;
        let (current, world) = self.system_at(index);
        Some(operation(current.system.as_mut(), world))
    }

    /// Keep the executing System exclusive while lending the rest of the schedule.
    pub(in crate::world) fn system_at(
        &mut self,
        index: usize,
    ) -> (&mut SystemInstance, SystemRuntimeAccess<'_>) {
        let mut world = self.runtime_access();
        let (before, tail) = world.instances.before.split_at_mut(index);
        let (current, after) = tail.split_first_mut().expect("schedule index");
        world.instances = SystemInstanceAccess {
            operations: world.instances.operations,
            before,
            current: Some(current.id),
            after,
        };
        (current, world)
    }
}

impl SystemInstanceAccess<'_> {
    pub(in crate::world) fn visit(
        &mut self,
        current: Option<&mut dyn systems::System>,
        mut callback: impl FnMut(&mut dyn systems::System),
    ) {
        for instance in &mut *self.before {
            callback(instance.system.as_mut());
        }
        if let Some(system) = current {
            callback(system);
        }
        for instance in &mut *self.after {
            callback(instance.system.as_mut());
        }
    }

    /// A nested mutation temporarily borrows its initiating System separately.
    pub(in crate::world) fn visit_selected(
        &mut self,
        slots: &[usize],
        mut current: Option<&mut dyn System>,
        mut callback: impl FnMut(&mut dyn System),
    ) {
        let split = self.before.len();
        for &slot in slots {
            if slot < split {
                callback(self.before[slot].system.as_mut());
            } else if slot == split {
                if let Some(system) = current.as_deref_mut() {
                    callback(system);
                }
            } else {
                callback(self.after[slot - split - 1].system.as_mut());
            }
        }
    }
}
