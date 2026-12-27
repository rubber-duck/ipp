//! Compiled constructors exposed by name to World-local declarations.
use super::{
    callbacks::{ColliderCallback, contact_rules},
    custom_shape::tapered_prism,
};
use crate::{EntityId, ErrorReason};
use rapier3d::{
    parry::query::{DefaultQueryDispatcher, PersistentQueryDispatcher},
    prelude::{ContactData, ContactManifoldData, NarrowPhase, SharedShape},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

type InstallQueryDispatcher = Arc<dyn Fn(&mut NarrowPhase) + Send + Sync>;

/// Compiled filter applied inside one completed scene query.
pub type PhysicsQueryPredicate = Box<
    dyn Fn(
            &rapier3d::prelude::PhysicsWorld,
            rapier3d::prelude::ColliderHandle,
            &rapier3d::prelude::Collider,
        ) -> bool
        + Send
        + Sync,
>;
/// Resolve a named query predicate and validate its parameters once per query.
pub type PhysicsQueryPredicateFactory = fn(&Value) -> Result<PhysicsQueryPredicate, ErrorReason>;

/// A pure constructor called during admission and on installation into the solver.
pub type PhysicsShapeFactory = fn(&Value) -> Result<SharedShape, ErrorReason>;

/// Build an independent callback for one collider incarnation.
pub type PhysicsCallbackFactory = fn(EntityId, &Value) -> Result<ColliderCallback, ErrorReason>;

/// Immutable after installation on the Physics System factory. Both native and WASM
/// compile the standard constructors; embedders can add application-specific names.
#[derive(Clone)]
pub struct PhysicsExtensions {
    shapes: BTreeMap<String, PhysicsShapeFactory>,
    predicates: BTreeMap<String, PhysicsQueryPredicateFactory>,
    callbacks: BTreeMap<String, PhysicsCallbackFactory>,
    install_dispatcher: Option<InstallQueryDispatcher>,
}

impl Default for PhysicsExtensions {
    fn default() -> Self {
        Self {
            install_dispatcher: None,
            shapes: BTreeMap::from([(
                "ipp.taperedPrism".to_owned(),
                tapered_prism as PhysicsShapeFactory,
            )]),
            predicates: BTreeMap::new(),
            callbacks: BTreeMap::from([(
                "ipp.contactRules".to_owned(),
                contact_rules as PhysicsCallbackFactory,
            )]),
        }
    }
}

impl PhysicsExtensions {
    /// Supply pair algorithms for application shapes before Rapier's built-in fallback.
    /// Each World constructs its own dispatcher when it first uses the solver.
    pub fn set_query_dispatcher<D>(
        &mut self,
        make_dispatcher: impl Fn() -> D + Send + Sync + 'static,
    ) where
        D: PersistentQueryDispatcher<ContactManifoldData, ContactData> + 'static,
    {
        self.install_dispatcher = Some(Arc::new(move |narrow_phase| {
            narrow_phase.set_query_dispatcher(make_dispatcher().chain(DefaultQueryDispatcher));
        }));
    }

    pub(super) fn configure(&self, narrow_phase: &mut NarrowPhase) {
        if let Some(install) = &self.install_dispatcher {
            install(narrow_phase);
        }
    }

    /// Install a query predicate under a scene-visible name.
    pub fn register_query_predicate(
        &mut self,
        name: &str,
        factory: PhysicsQueryPredicateFactory,
    ) -> Result<(), ErrorReason> {
        register(&mut self.predicates, name, factory)
    }

    pub(super) fn query_predicate(
        &self,
        name: &str,
        value: &Value,
    ) -> Result<PhysicsQueryPredicate, ErrorReason> {
        self.predicates.get(name).ok_or(ErrorReason::InvalidValue)?(value)
    }

    /// Install a shape constructor under a unique, case-sensitive scene name.
    pub fn register_shape(
        &mut self,
        name: &str,
        factory: PhysicsShapeFactory,
    ) -> Result<(), ErrorReason> {
        register(&mut self.shapes, name, factory)
    }

    /// Install a runtime callback constructor under a unique scene name.
    pub fn register_callback(
        &mut self,
        name: &str,
        factory: PhysicsCallbackFactory,
    ) -> Result<(), ErrorReason> {
        register(&mut self.callbacks, name, factory)
    }

    pub(super) fn shape(&self, name: &str, parameters: &Value) -> Result<SharedShape, ErrorReason> {
        self.shapes.get(name).ok_or(ErrorReason::InvalidGeometry)?(parameters)
    }

    pub(super) fn callback(
        &self,
        owner: EntityId,
        description: &str,
    ) -> Result<Option<ColliderCallback>, ErrorReason> {
        if description.is_empty() {
            return Ok(None);
        }
        let spec: CallbackSpec =
            serde_json::from_str(description).map_err(|_| ErrorReason::InvalidValue)?;
        Ok(Some(self
            .callbacks
            .get(&spec.name)
            .ok_or(ErrorReason::InvalidValue)?(
            owner,
            &spec.parameters,
        )?))
    }
}

fn register<T>(
    entries: &mut BTreeMap<String, T>,
    name: &str,
    factory: T,
) -> Result<(), ErrorReason> {
    if name.is_empty() || entries.contains_key(name) {
        return Err(ErrorReason::InvalidValue);
    }
    entries.insert(name.to_owned(), factory);
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CallbackSpec {
    name: String,
    parameters: Value,
}

pub(super) fn parameters<T: DeserializeOwned>(value: &Value) -> Result<T, ErrorReason> {
    T::deserialize(value).map_err(|_| ErrorReason::InvalidValue)
}

#[cfg(test)]
#[path = "extensions_tests.rs"]
mod tests;
