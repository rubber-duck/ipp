//! Pure operation impact discovery and scoped, fallible delivery admission.

use super::EntityAliases;
use crate::systems::SystemOperationPreparationContext;
use crate::world::WorldContext;
use crate::{Command, EntityId, ErrorReason};

impl WorldContext<'_> {
    pub(in crate::world) fn operation_effect_demand(
        &self,
        command: &Command,
        aliases: &EntityAliases,
    ) -> Result<crate::OperationEffectDemand, ErrorReason> {
        self.world.manifest.admit_command(command)?;
        let context = SystemOperationPreparationContext {
            world_data: self.world,
            aliases,
            topology: self.topology,
            command,
        };
        // An adopting operation may report that it found its target present.
        let mut demand = crate::OperationEffectDemand {
            adopting: matches!(
                command,
                Command::Create {
                    adopt: true,
                    ..
                } | Command::InsertComponent {
                    adopt: true,
                    ..
                }
            ),
            ..Default::default()
        };
        for &slot in &self.instances.operations.effects {
            self.instances.before[slot]
                .system
                .operation_effect_demand(&context, &mut demand)?;
        }
        Ok(demand)
    }

    pub(in crate::world) fn apply_admitted_operation(
        &mut self,
        command: &Command,
        aliases: &mut EntityAliases,
        created: &mut Vec<(u32, EntityId)>,
        effects: &mut Vec<crate::OperationEffect>,
        sink: &mut dyn crate::OperationEffectSink,
    ) -> Result<(), ErrorReason> {
        let demand = self.operation_effect_demand(command, aliases)?;
        effects
            .try_reserve(demand.max_records + usize::from(demand.adopting))
            .map_err(|_| ErrorReason::Capacity)?;
        if let Err(error) = sink.reserve(&demand) {
            sink.settle();
            return Err(error);
        }
        let start = effects.len();
        let result = self
            .runtime_access()
            .apply_prepared_operation(None, command, aliases, created, effects);
        for effect in &effects[start..] {
            sink.emit(effect.clone());
        }
        sink.settle();
        result
    }
}
