//! Animation-owned persistent descriptions and entity remapping.

use crate::systems::animation::{
    AnimationControllerId, AnimationControllerSnapshot, AnimationDriverDescription,
    AnimationSystem, AnimationTrackTarget, AnimationTransitionStartTime, AnimationValue,
    system_state::AnimationTransitionSource,
};
use crate::{EntityId, EntityPersistentId};
use std::collections::BTreeMap;

/// Version 9 retains procedural cursor motion beside applied contributions.
const STATE_VERSION: u32 = 9;

/// Complete persistent controller state, including deleted identity high-water.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationPersistentState {
    /// Next fresh identity; never less than any existing or previously used ID.
    pub next_id: u64,
    /// Controllers in identity order.
    pub controllers: Vec<AnimationControllerSnapshot>,
    /// Semantic state for active crossfades, keyed by controller identity.
    pub transitions: Vec<AnimationPersistentTransition>,
    /// Controllers awaiting a negative-speed directional start after clip readiness.
    pub directional_starts: Vec<AnimationControllerId>,
    /// What each controller has added to its fields. Component storage holds the
    /// fields with these contributions in them; stopping subtracts them.
    pub contributions: Vec<AnimationPersistentContribution>,
}

impl Default for AnimationPersistentState {
    fn default() -> Self {
        Self {
            next_id: 1,
            controllers: Vec::new(),
            transitions: Vec::new(),
            directional_starts: Vec::new(),
            contributions: Vec::new(),
        }
    }
}

/// A controller's contribution to one field.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationPersistentContribution {
    /// Contributing controller.
    pub controller: AnimationControllerId,
    /// Driven entity.
    pub target: EntityId,
    /// Driven property, with dynamic properties resolved to their keys.
    pub property: AnimationTrackTarget,
    /// What the controller has added: a float delta, or a rotation composed on
    /// the right of the field.
    pub value: AnimationValue,
}

/// Contribution captured when a crossfade is interrupted; it fades out.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationFrozenTransitionValue {
    /// Entity whose property was captured.
    pub target: EntityId,
    /// Property or single joint represented by this sparse value.
    pub property: AnimationTrackTarget,
    /// Frozen outgoing contribution at the interruption boundary.
    pub value: AnimationValue,
}

/// Durable outgoing side of an active crossfade.
#[derive(Clone, Debug, PartialEq)]
pub enum AnimationPersistentTransitionSource {
    /// Independently advancing outgoing controller.
    Live(AnimationControllerSnapshot),
    /// Sparse composite captured from an interrupted transition.
    Frozen {
        /// Captured contributions.
        values: Vec<AnimationFrozenTransitionValue>,
        /// Declaration metadata used only to rebuild stable output bindings.
        bindings: AnimationControllerSnapshot,
        /// Prior destination time used by deferred preserve and phase matching.
        reference_time: f64,
        /// Prior destination duration used by deferred phase matching.
        reference_duration: f64,
    },
}

impl AnimationPersistentTransitionSource {
    pub(super) fn controller(&self) -> &AnimationControllerSnapshot {
        match self {
            Self::Live(controller) => controller,
            Self::Frozen {
                bindings,
                ..
            } => bindings,
        }
    }
}

/// Persistent crossfade state; the destination remains the ordinary controller snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationPersistentTransition {
    /// Controller identity shared with the destination snapshot.
    pub id: AnimationControllerId,
    /// Durable outgoing side.
    pub source: AnimationPersistentTransitionSource,
    /// Deferred destination clock policy.
    pub start_time: AnimationTransitionStartTime,
}

impl AnimationSystem {
    /// Snapshot controller declarations, clocks and what each controller has
    /// added to its fields, never resolved runtime bindings.
    pub fn persistent_state(&self) -> AnimationPersistentState {
        let transitions = self
            .state
            .controllers
            .iter()
            .filter_map(|(&id, controller)| {
                let transition = controller.transition.as_deref()?;
                let source = match &transition.source {
                    AnimationTransitionSource::Live(source) => {
                        AnimationPersistentTransitionSource::Live(source.snapshot.clone())
                    }
                    AnimationTransitionSource::Frozen {
                        values,
                        bindings,
                        reference_time,
                        reference_duration,
                        ..
                    } => AnimationPersistentTransitionSource::Frozen {
                        values: transition
                            .program
                            .as_ref()
                            .map(|program| program.persistent_frozen_values())
                            .unwrap_or_else(|| values.clone())
                            .into_iter()
                            .map(|value| AnimationFrozenTransitionValue {
                                target: value.target,
                                property: value.property,
                                value: value.value,
                            })
                            .collect(),
                        bindings: bindings.snapshot.clone(),
                        reference_time: *reference_time,
                        reference_duration: *reference_duration,
                    },
                };
                Some(AnimationPersistentTransition {
                    id,
                    source,
                    start_time: if transition.program.is_some() {
                        AnimationTransitionStartTime::Seek(controller.snapshot.time)
                    } else {
                        transition.start_time
                    },
                })
            })
            .collect();
        AnimationPersistentState {
            next_id: self.state.next_id,
            controllers: self
                .state
                .controllers
                .values()
                .map(|controller| controller.snapshot.clone())
                .collect(),
            transitions,
            directional_starts: self
                .state
                .controllers
                .iter()
                .filter_map(|(&id, controller)| controller.directional_start_pending.then_some(id))
                .collect(),
            contributions: self
                .state
                .controllers
                .iter()
                .flat_map(|(&id, controller)| {
                    controller
                        .contributions
                        .entries()
                        .iter()
                        .filter(|(_, value)| !value.is_empty())
                        .map(move |(identity, value)| AnimationPersistentContribution {
                            controller: id,
                            target: identity.entity,
                            property: identity.property.clone(),
                            value: value.value(),
                        })
                })
                .collect(),
        }
    }

    pub(in crate::world) fn save_persistent_state(
        &self,
        ids: &BTreeMap<EntityId, EntityPersistentId>,
        bytes: &mut usize,
        max_bytes: usize,
    ) -> Result<AnimationPersistentState, String> {
        let mut charge = |size| -> Result<(), String> {
            *bytes = bytes.checked_add(size).ok_or("Snapshot size overflow")?;
            if *bytes > max_bytes {
                return Err("Snapshot byte budget exhausted".into());
            }
            Ok(())
        };

        // Validate the borrowed graph before allocating owned descriptions.
        for controller in self.state.controllers.values() {
            charge(128)?;
            for driver in &controller.snapshot.description.drivers {
                let payload = match &driver.property {
                    AnimationTrackTarget::DynamicProperty {
                        name,
                        ..
                    } => name.len(),
                    AnimationTrackTarget::EntityLink => driver.entity_bindings.len() * 8,
                    property => property.indices().len() * 4,
                };
                charge(128 + driver.source.len() + payload)?;
                if !ids.contains_key(&driver.target) {
                    return Err("Animation references excluded or missing entity".into());
                }
                validate_binding_ids(driver, ids)?;
            }
        }

        let directional_count = self
            .state
            .controllers
            .values()
            .filter(|controller| controller.directional_start_pending)
            .count();
        charge(directional_count.saturating_mul(8))?;

        for controller in self.state.controllers.values() {
            let Some(transition) = controller.transition.as_deref() else {
                continue;
            };
            let source = match &transition.source {
                AnimationTransitionSource::Live(source) => source,
                AnimationTransitionSource::Frozen {
                    values,
                    bindings,
                    ..
                } => {
                    for value in values {
                        charge(160 + value.property.owned_bytes())?;
                        if !ids.contains_key(&value.target) {
                            return Err(
                                "Animation transition references excluded or missing entity".into(),
                            );
                        }
                    }
                    bindings
                }
            };
            for driver in &source.snapshot.description.drivers {
                charge(128 + driver.source.len() + driver.property.owned_bytes())?;
                if !ids.contains_key(&driver.target) {
                    return Err("Animation transition references excluded or missing entity".into());
                }
                validate_binding_ids(driver, ids)?;
            }
        }

        let mut state = self.persistent_state();
        let persistent_id = |target: EntityId| ids.get(&target).map(|id| EntityId::from_bits(id.0));
        for contribution in &mut state.contributions {
            charge(64 + contribution.property.owned_bytes())?;
            contribution.target = persistent_id(contribution.target)
                .ok_or("Animation contribution references excluded or missing entity")?;
        }
        state.map_controller_targets(persistent_id)?;
        Ok(state)
    }
}

impl AnimationPersistentState {
    /// Encode this subsystem's versioned controller descriptions, clocks and contributions.
    pub fn encode(&self, max_bytes: usize) -> Result<Vec<u8>, String> {
        super::codec::validate_values(self)?;
        let mut writer =
            crate::services::world_serialization::binary::WorldBinaryWriter::new(max_bytes);
        writer.u32(STATE_VERSION)?;
        super::codec::encode(&mut writer, self)?;
        Ok(writer.bytes)
    }

    /// Decode bounded controller state; World restoration resolves its durable targets.
    pub fn decode(bytes: &[u8], max_bytes: usize) -> Result<Self, String> {
        if bytes.len() > max_bytes {
            return Err("Animation state byte budget exhausted".into());
        }
        let mut reader =
            crate::services::world_serialization::binary::WorldBinaryReader::new(bytes, max_bytes);
        let version = reader.u32()?;
        if version != STATE_VERSION {
            return Err("Unsupported animation state version".into());
        }
        let state = super::codec::decode(&mut reader)?;
        reader.end()?;
        super::codec::validate_values(&state)?;
        Ok(state)
    }

    /// Validate durable targets against the captured authored entity/component set.
    pub fn validate_entities(
        &self,
        entities: &[crate::services::world_serialization::WorldSerializedEntity],
    ) -> Result<(), String> {
        let entities: BTreeMap<_, _> = entities
            .iter()
            .map(|entity| (entity.persistent_id.0, entity))
            .collect();

        let check_target = |target: EntityId, property: &AnimationTrackTarget, role: &str| {
            let entity = entities.get(&target.to_bits()).ok_or_else(|| {
                format!("Animation {role} references an excluded or missing entity")
            })?;
            if let Some(component) = property.component()
                && !entity
                    .components
                    .iter()
                    .any(|value| value.type_id() == component)
            {
                return Err(format!(
                    "Animation {role} references an excluded or missing component"
                ));
            }
            Ok(())
        };

        let check_controller = |controller: &AnimationControllerSnapshot| -> Result<(), String> {
            for driver in &controller.description.drivers {
                check_target(driver.target, &driver.property, "driver")?;
                if driver
                    .entity_bindings
                    .iter()
                    .any(|id| !entities.contains_key(&id.to_bits()))
                {
                    return Err(
                        "Animation structural key references an excluded or missing entity".into(),
                    );
                }
            }
            Ok(())
        };

        for controller in &self.controllers {
            check_controller(controller)?;
        }
        for transition in &self.transitions {
            check_controller(transition.source.controller())?;
            if let AnimationPersistentTransitionSource::Frozen {
                values,
                ..
            } = &transition.source
            {
                for value in values {
                    check_target(value.target, &value.property, "transition")?;
                }
            }
        }
        for contribution in &self.contributions {
            check_target(contribution.target, &contribution.property, "contribution")?;
        }
        Ok(())
    }

    pub(in crate::world) fn remap_entities(
        mut self,
        ids: &BTreeMap<EntityPersistentId, EntityId>,
    ) -> Result<Self, String> {
        let runtime_id = |target: EntityId| ids.get(&EntityPersistentId(target.to_bits())).copied();
        self.map_controller_targets(runtime_id)?;
        for contribution in &mut self.contributions {
            contribution.target = runtime_id(contribution.target)
                .ok_or("Missing persistent animation contribution target")?;
        }
        Ok(self)
    }

    // Both directions operate on an owned snapshot. Failed lookup discards it
    // without publishing a partially translated controller.
    fn map_controller_targets(
        &mut self,
        map: impl Fn(EntityId) -> Option<EntityId>,
    ) -> Result<(), String> {
        let remap = |controller: &mut AnimationControllerSnapshot| -> Result<(), String> {
            for driver in &mut controller.description.drivers {
                driver.target =
                    map(driver.target).ok_or("Missing persistent animation transition target")?;
                for binding in &mut driver.entity_bindings {
                    *binding = map(*binding).ok_or("Missing persistent structural binding")?;
                }
            }
            Ok(())
        };

        for controller in &mut self.controllers {
            remap(controller)?;
        }
        for transition in &mut self.transitions {
            match &mut transition.source {
                AnimationPersistentTransitionSource::Live(source) => remap(source)?,
                AnimationPersistentTransitionSource::Frozen {
                    values,
                    bindings,
                    ..
                } => {
                    remap(bindings)?;
                    for value in values {
                        value.target = map(value.target)
                            .ok_or("Missing persistent animation transition target")?;
                    }
                }
            }
        }
        Ok(())
    }
}

fn validate_binding_ids(
    driver: &AnimationDriverDescription,
    ids: &BTreeMap<EntityId, EntityPersistentId>,
) -> Result<(), String> {
    if driver
        .entity_bindings
        .iter()
        .any(|entity| !ids.contains_key(entity))
    {
        return Err("Animation structural key references excluded or missing entity".into());
    }
    Ok(())
}
