//! Command application against staged component state.
//!
//! Entity identity work lives in [`entities`](crate::world::entities); this
//! module only hosts per-command component mutation. Ownership lives in
//! [`world`](crate::world).

use std::collections::BTreeSet;

use crate::components::registry;
use crate::world::WorldMutationState;
use crate::world::mutation::EntityAliases;
use crate::world::world_state::ComponentStateInstance;
use crate::{Command, ComponentValue, EntityId, EntityRef, ErrorReason, FieldValue, FieldWrite};

impl WorldMutationState {
    pub(in crate::world) fn apply(
        &mut self,
        components: &registry::ComponentStorage,
        command: &Command,
        aliases: &mut EntityAliases,
        created: &mut Vec<(u32, EntityId)>,
    ) -> Result<(), ErrorReason> {
        match command {
            Command::Create {
                alias,
                metadata,
                adopt,
            } => {
                self.create_entity(*alias, metadata, *adopt, aliases, created)?;
            }
            Command::Delete {
                entity,
            } => {
                let id = self.resolve(entity, aliases)?;
                self.delete_entity(id);
            }
            Command::SetMetadata {
                entity,
                metadata,
            } => {
                let id = self.resolve(entity, aliases)?;
                self.set_metadata(id, metadata.clone())?;
            }
            Command::PlaceEntity {
                entity,
                placement,
            } => {
                let entity = self.resolve(entity, aliases)?;
                let value = self.resolve_placement(entity, placement, aliases)?;
                self.links.set(entity, value)?;
            }
            Command::DeleteSubtree {
                root,
            } => {
                let root = self.resolve(root, aliases)?;
                for entity in self.links.subtree(root) {
                    self.delete_entity(entity);
                }
            }
            Command::InsertComponent {
                entity,
                component,
                fields,
                adopt,
            } => {
                let id = self.resolve(entity, aliases)?;

                // Adoption writes the listed fields over an existing component.
                if *adopt && self.component_incarnation(id, *component).is_some() {
                    let fields = fields
                        .iter()
                        .map(|field| self.field(*component, field.clone(), aliases))
                        .collect::<Result<Vec<_>, _>>()?;
                    self.write_component_fields(components, id, *component, &fields)?;
                    self.operation_adopted = true;
                    return Ok(());
                }
                let mut value = registry::create(*component)?;
                for field in fields {
                    registry::assign(&mut value, &self.field(*component, field.clone(), aliases)?)?;
                }
                // A whole insertion validates the complete value once,
                // independently of the order of its field assignments.
                value.validate_lifecycle()?;
                self.insert_component_value(id, value)?;
            }
            Command::InsertComponentValue {
                entity,
                value,
            } => {
                let id = self.resolve(entity, aliases)?;
                for (offset, field) in value.fields() {
                    value.validate_field_lifecycle(offset)?;
                    if matches!(field, crate::components::schema::FieldValue::F32(value) if !value.is_finite())
                    {
                        return Err(ErrorReason::InvalidValue);
                    }
                    if let crate::components::schema::FieldValue::Entity(entity) = field
                        && !(entity.to_bits() == 0
                            && ComponentValue::accepts_null_entity(value.type_id(), offset))
                    {
                        self.resolve(&EntityRef::Handle(entity), aliases)?;
                    }
                }
                value.validate_lifecycle()?;
                self.insert_component_value(id, ComponentValue::clone(value))?;
            }
            Command::SetField {
                entity,
                component,
                field,
            } => {
                let id = self.resolve(entity, aliases)?;
                let field = self.field(*component, field.clone(), aliases)?;
                self.write_component_field(components, id, *component, &field)?;
            }
            Command::SetFieldIf {
                entity,
                component,
                field,
                expected,
            } => {
                let id = self.resolve(entity, aliases)?;
                let field = self.field(*component, field.clone(), aliases)?;
                let expected = self.field(
                    *component,
                    FieldWrite {
                        offset: field.offset,
                        value: FieldValue::clone(expected),
                    },
                    aliases,
                )?;
                self.edit_component(components, id, *component, |value| {
                    if !registry::field_matches(value, &expected)? {
                        return Err(ErrorReason::ValueMismatch);
                    }
                    registry::write_stored_field(value, &field)
                })?;
                self.explicit_fields.insert((id, *component, field.offset));
            }
            Command::SetDynamicProperty {
                entity,
                component,
                name,
                value,
            } => {
                let id = self.resolve(entity, aliases)?;
                let (key, old) =
                    self.stage_dynamic_property(components, id, *component, |properties| {
                        let old = properties.key(name);
                        let key = properties
                            .set(name, value.clone())
                            .map_err(|_| ErrorReason::InvalidValue)?;
                        Ok((key, old))
                    })?;
                if let Some(old) = old {
                    self.explicit_fields.insert((id, *component, old));
                }
                self.explicit_fields.insert((id, *component, key));
            }
            Command::RemoveDynamicProperty {
                entity,
                component,
                name,
            } => {
                let id = self.resolve(entity, aliases)?;
                let removed =
                    self.stage_dynamic_property(components, id, *component, |properties| {
                        Ok(properties.remove(name))
                    })?;
                if let Some(key) = removed {
                    self.explicit_fields.insert((id, *component, key));
                }
            }
            Command::RemoveComponent {
                entity,
                component,
            } => {
                let id = self.resolve(entity, aliases)?;
                ComponentValue::field_count(*component)
                    .map_err(|_| ErrorReason::UnknownComponent)?;
                if self.component_incarnation(id, *component).is_none() {
                    return Err(ErrorReason::MissingComponent);
                }
                self.stage_value(id, *component, None);
                self.entities_state
                    .entities
                    .get_mut(&id)
                    .expect("resolved entity")
                    .components
                    .remove(component);
            }
            _ => return Err(ErrorReason::InvalidValue),
        }
        Ok(())
    }

    /// Update one field in place without changing the component incarnation.
    /// A write whose result fails validation has no effect.
    pub(in crate::world) fn write_component_field(
        &mut self,
        components: &registry::ComponentStorage,
        id: EntityId,
        component: u16,
        field: &FieldWrite,
    ) -> Result<(), ErrorReason> {
        self.edit_component(components, id, component, |value| {
            registry::write_stored_field(value, field)
        })?;
        self.explicit_fields.insert((id, component, field.offset));
        Ok(())
    }

    /// Write several fields of an existing component in place, keeping its
    /// incarnation. The writes are validated together on a candidate first, so
    /// an invalid write leaves the component unchanged.
    pub(in crate::world) fn write_component_fields(
        &mut self,
        components: &registry::ComponentStorage,
        id: EntityId,
        component: u16,
        fields: &[FieldWrite],
    ) -> Result<(), ErrorReason> {
        let mut candidate = self.component(components, id, component)?;
        for field in fields {
            registry::write(&mut candidate, field)?;
        }
        if candidate.validates_after_operation() {
            candidate.validate_lifecycle()?;
        }

        self.stage_value(id, component, Some(candidate));
        for field in fields {
            self.explicit_fields.insert((id, component, field.offset));
        }
        Ok(())
    }

    /// Apply one dynamic-property operation to a present component's staged
    /// copy. A component that validates after every operation checks a
    /// candidate first, so a rejected operation has no effect. Any other
    /// component changes its staged copy in place: `edit` either succeeds or
    /// leaves the properties unchanged, and a property write touches no other
    /// field, so a batch copies the component once however many properties it
    /// writes.
    fn stage_dynamic_property<T>(
        &mut self,
        components: &registry::ComponentStorage,
        id: EntityId,
        component: u16,
        edit: impl FnOnce(&mut crate::DynamicProperties) -> Result<T, ErrorReason>,
    ) -> Result<T, ErrorReason> {
        self.edit_component(components, id, component, |value| {
            if !value.validates_after_operation() {
                return edit(
                    value
                        .dynamic_properties_mut()
                        .ok_or(ErrorReason::InvalidField)?,
                );
            }
            let mut candidate = value.clone();
            let result = edit(
                candidate
                    .dynamic_properties_mut()
                    .ok_or(ErrorReason::InvalidField)?,
            )?;
            candidate.validate_lifecycle()?;
            *value = candidate;
            Ok(result)
        })
    }

    fn insert_component_value(
        &mut self,
        id: EntityId,
        value: ComponentValue,
    ) -> Result<(), ErrorReason> {
        registry::validate_asset_references(&value)?;
        let component = value.type_id();
        let incarnation = self.incarnation()?;
        self.stage_value(id, component, Some(value));
        self.entities_state
            .entities
            .get_mut(&id)
            .expect("resolved entity")
            .components
            .insert(
                component,
                ComponentStateInstance {
                    incarnation,
                },
            );
        Ok(())
    }

    /// Insert, with its defaults, every missing required component of the
    /// components present on the entities this operation touched. Required
    /// components are ordinary components: they stay when their dependent is
    /// removed, and a client may write or remove them like any other.
    pub(in crate::world) fn insert_required_components(&mut self) -> Result<(), ErrorReason> {
        // Field edits cannot change the type's declared requirements.
        let entities: BTreeSet<_> = self
            .operation_components
            .iter()
            .filter_map(|(&(entity, component), &previous)| {
                (self.component_incarnation(entity, component) != previous).then_some(entity)
            })
            .collect();
        for entity in entities {
            let Some(record) = self.entities_state.entities.get(&entity) else {
                continue;
            };
            let mut pending: Vec<_> = record
                .components
                .keys()
                .flat_map(|&component| ComponentValue::required_components(component))
                .copied()
                .collect();
            let mut visited = BTreeSet::new();
            let mut missing = Vec::new();
            while let Some(required) = pending.pop() {
                if !visited.insert(required) {
                    continue;
                }
                pending.extend_from_slice(ComponentValue::required_components(required));
                if record.input(required).is_none() {
                    missing.push(required);
                }
            }
            missing.sort_unstable();
            for required in missing {
                self.insert_component_value(entity, registry::create(required)?)?;
            }
        }
        Ok(())
    }
}
