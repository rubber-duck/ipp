//! Read access to staged and retained component values.
//!

use crate::components::registry;
use crate::world::{WorldEntityState, WorldMutationState};
use crate::{ComponentValue, EntityId, ErrorReason};

impl WorldEntityState {
    pub(in crate::world) fn component_incarnation(
        &self,
        entity: EntityId,
        component: u16,
    ) -> Option<u64> {
        Some(self.entities.get(&entity)?.input(component)?.incarnation)
    }

    pub(in crate::world) fn input_value(
        &self,
        components: &registry::ComponentStorage,
        entity: EntityId,
        component: u16,
    ) -> Option<ComponentValue> {
        self.entities.get(&entity)?.input(component)?;
        if let Some(value) = self.changed.candidate(&(entity, component)) {
            return Some(value.clone());
        }
        let mut value = components.get(component, entity.index() as usize)?;
        if self.evaluated_target == Some((entity, component)) {
            for (offset, property) in &self.evaluated_properties {
                value.set_field(*offset, property.clone()).ok()?;
            }
        }
        Some(value)
    }

    pub(in crate::world) fn input_field(
        &self,
        components: &registry::ComponentStorage,
        entity: EntityId,
        component: u16,
        offset: u32,
    ) -> Option<crate::components::schema::FieldValue> {
        self.entities.get(&entity)?.input(component)?;
        if let Some(value) = self.changed.candidate(&(entity, component)) {
            return value.field(offset).ok();
        }
        if self.evaluated_target == Some((entity, component))
            && let Some((_, value)) = self
                .evaluated_properties
                .iter()
                .find(|(key, _)| *key == offset)
        {
            return Some(value.clone());
        }
        components.field(component, entity.index() as usize, offset)
    }

    pub(in crate::world) fn input_skeleton<'a>(
        &'a self,
        components: &'a registry::ComponentStorage,
        entity: EntityId,
    ) -> Option<std::borrow::Cow<'a, crate::components::Skeleton>> {
        self.entities
            .get(&entity)?
            .input(ComponentValue::SKELETON)?;
        let value = match self.changed.candidate(&(entity, ComponentValue::SKELETON)) {
            Some(ComponentValue::Skeleton(value)) => value,
            Some(_) => return None,
            None => components.skeleton(entity.index() as usize)?,
        };
        Some(std::borrow::Cow::Borrowed(value))
    }
}

impl WorldMutationState {
    /// The current value of a present component, or the reason it cannot be read.
    pub(in crate::world) fn component(
        &self,
        components: &registry::ComponentStorage,
        id: EntityId,
        component: u16,
    ) -> Result<ComponentValue, ErrorReason> {
        ComponentValue::field_count(component).map_err(|_| ErrorReason::UnknownComponent)?;
        self.entities_state
            .input_value(components, id, component)
            .ok_or(ErrorReason::MissingComponent)
    }
}
