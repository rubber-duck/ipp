//! A batch edits a single transient component candidate until commit. Retained
//! storage stays intact while Systems invalidate old bindings.

use crate::components::registry;
use crate::world::WorldMutationState;
use crate::{ComponentValue, EntityId, ErrorReason};

impl WorldMutationState {
    /// Record the identity before the first touch of this operation, separately
    /// from the identity that still occupies the typed slot until commit.
    pub(in crate::world) fn stage_value(
        &mut self,
        entity: EntityId,
        component: u16,
        value: Option<ComponentValue>,
    ) {
        let key = (entity, component);
        let previous = self.component_incarnation(entity, component);
        self.operation_components.entry(key).or_insert(previous);
        self.changed.touch(key, previous).candidate = value;
    }

    /// Edit in place after the first write. The edit must leave the value
    /// unchanged on error. Rejected edits never create a new change entry.
    pub(super) fn edit_component<T>(
        &mut self,
        components: &registry::ComponentStorage,
        entity: EntityId,
        component: u16,
        edit: impl FnOnce(&mut ComponentValue) -> Result<T, ErrorReason>,
    ) -> Result<T, ErrorReason> {
        ComponentValue::field_count(component).map_err(|_| ErrorReason::UnknownComponent)?;
        let key = (entity, component);
        let previous = self
            .component_incarnation(entity, component)
            .ok_or(ErrorReason::MissingComponent)?;
        let result = if let Some(value) = self.changed.candidate_mut(&key) {
            edit(value)?
        } else {
            let mut value = components
                .get(component, entity.index() as usize)
                .ok_or(ErrorReason::MissingComponent)?;
            let result = edit(&mut value)?;
            self.changed.touch(key, Some(previous)).candidate = Some(value);
            result
        };
        self.operation_components
            .entry(key)
            .or_insert(Some(previous));
        Ok(result)
    }
}
