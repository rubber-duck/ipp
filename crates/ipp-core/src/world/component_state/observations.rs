//! Record only lifetime transitions. Field watches sample evaluated values
//! after the frame, so ordinary writes never need copying or replay.

use crate::world::WorldMutationState;
use crate::world::systems::lifecycle_publisher::{ComponentLifecycleKind, LifecycleObservation};

impl WorldMutationState {
    pub(in crate::world) fn record_component_observations(&mut self) {
        let state = &mut self.entities_state;
        for (&(entity, component), &previous_incarnation) in &state.operation_components {
            let incarnation = state.component_incarnation(entity, component);
            let kind = match (previous_incarnation, incarnation) {
                (None, Some(_)) => ComponentLifecycleKind::Inserted,
                (Some(_), None) => ComponentLifecycleKind::Removed,
                (Some(old), Some(new)) if old != new => ComponentLifecycleKind::Replaced,
                _ => continue,
            };
            state
                .lifecycle_effects
                .push(LifecycleObservation::Component {
                    entity,
                    component,
                    kind,
                    previous_incarnation,
                    incarnation,
                });
        }
    }
}
