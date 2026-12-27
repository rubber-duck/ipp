//! Per-collider native programs. The Host clock is the only caller of the solver.
use super::{extensions::parameters, geometry::require};
use crate::{EntityId, ErrorReason};
use rapier3d::prelude::*;
use serde::Deserialize;
use std::{collections::BTreeMap, sync::Mutex};

/// Read-only fixed-step view of the collider that installed this program.
pub struct PhysicsStepContext<'a> {
    /// The receiving World's solver.
    pub world: &'a PhysicsWorld,
    /// Current collider, valid for this invocation.
    pub collider: ColliderHandle,
    /// One-based fixed step inside the frame.
    pub substep: u8,
}

/// A program runs in the solver process. Optional finite scalar results are published
/// after the World completes evaluation. Methods may retain program-local state.
pub trait PhysicsRuntimeCallback: Send + Sync {
    /// Sample before collision detection and integration.
    fn before_step(&self, _: &PhysicsStepContext<'_>) -> Option<f32> {
        None
    }

    /// Return the solver flags for a pair, or reject it entirely.
    fn filter_contact(&self, _: ColliderHandle, _: &PairFilterContext<'_>) -> Option<SolverFlags> {
        Some(SolverFlags::default())
    }

    /// Decide whether to compute a sensor intersection.
    fn filter_intersection(&self, _: ColliderHandle, _: &PairFilterContext<'_>) -> bool {
        true
    }

    /// Edit Rapier's actual rigid or soft contact data and optionally return a result.
    fn modify_contacts(
        &self,
        _: ColliderHandle,
        _: &mut ContactModificationContext<'_>,
    ) -> Option<f32> {
        None
    }

    /// Sample after integration.
    fn after_step(&self, _: &PhysicsStepContext<'_>) -> Option<f32> {
        None
    }
}

/// One validated binding. Pair hooks are requested only for their selected Rapier phases.
pub struct ColliderCallback {
    /// Collision phases in which this program participates.
    pub active: ActiveHooks,
    /// Enable the before/after fixed-step methods.
    pub observe_steps: bool,
    /// One instance per installed collider.
    pub program: Box<dyn PhysicsRuntimeCallback>,
}

/// Phase producing an observation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum PhysicsCallbackKind {
    /// Pre-integration sample.
    BeforeStep,
    /// Contact filter result (-1 rejects, otherwise solver flag bits).
    Contact,
    /// Sensor filter result (0 or 1).
    Intersection,
    /// Value supplied by a solver-contact modifier.
    Modify,
    /// Post-integration sample.
    AfterStep,
}

/// One runtime callback result, published in a completed-frame page.
#[derive(Clone, Debug, PartialEq)]
pub struct PhysicsCallbackSample {
    /// One-based fixed step in the frame.
    pub substep: u8,
    /// Collider entity that owns the program.
    pub owner: EntityId,
    /// Other collider or soft-body owner for a pair invocation.
    pub other: Option<EntityId>,
    /// Executed phase.
    pub kind: PhysicsCallbackKind,
    /// Finite callback result.
    pub value: f32,
}

#[derive(Default)]
pub(super) struct RuntimeCallbacks {
    bindings: BTreeMap<EntityId, (ColliderHandle, ColliderCallback)>,
    substep: u8,
    samples: Mutex<Vec<PhysicsCallbackSample>>,
    pub frame: Vec<PhysicsCallbackSample>,
}

impl RuntimeCallbacks {
    pub fn insert(&mut self, id: EntityId, handle: ColliderHandle, callback: ColliderCallback) {
        self.bindings.insert(id, (handle, callback));
    }

    pub fn remove(&mut self, id: EntityId) {
        self.bindings.remove(&id);
    }

    fn record(
        &self,
        owner: EntityId,
        other: Option<EntityId>,
        kind: PhysicsCallbackKind,
        value: f32,
    ) {
        if value.is_finite() {
            self.samples
                .lock()
                .expect("callback buffer")
                .push(PhysicsCallbackSample {
                    substep: self.substep,
                    owner,
                    other,
                    kind,
                    value,
                });
        }
    }

    fn sample_steps(&self, world: &PhysicsWorld, before: bool) {
        for (&owner, (handle, binding)) in &self.bindings {
            if !binding.observe_steps || !world.colliders.contains(*handle) {
                continue;
            }
            let context = PhysicsStepContext {
                world,
                collider: *handle,
                substep: self.substep,
            };
            let (kind, value) = if before {
                (
                    PhysicsCallbackKind::BeforeStep,
                    binding.program.before_step(&context),
                )
            } else {
                (
                    PhysicsCallbackKind::AfterStep,
                    binding.program.after_step(&context),
                )
            };
            if let Some(value) = value {
                self.record(owner, None, kind, value);
            }
        }
    }

    pub fn step(&mut self, world: &mut PhysicsWorld, events: &ChannelEventCollector, substep: u8) {
        self.substep = substep;
        self.sample_steps(world, true);
        world.step_with_events(self, events);
        self.sample_steps(world, false);
        let samples = self.samples.get_mut().expect("callback buffer");
        samples.sort_by_key(|s| (s.kind, s.owner, s.other));
        self.frame.append(samples);
    }

    fn participants(
        &self,
        colliders: &ColliderSet,
        bodies: &RigidBodySet,
        a: ColliderHandle,
        b: ColliderHandle,
    ) -> [(EntityId, ColliderHandle, Option<EntityId>); 2] {
        let owner = |h: ColliderHandle| {
            let c = &colliders[h];
            let id = if c.user_data != 0 {
                c.user_data
            } else {
                c.parent()
                    .and_then(|p| bodies.get(p))
                    .map_or(0, |p| p.user_data)
            };
            (id != 0).then(|| EntityId::from_bits(id as u64))
        };
        let (first, second) = (owner(a), owner(b));
        let mut pair = [
            (first.unwrap_or_default(), a, second),
            (second.unwrap_or_default(), b, first),
        ];
        pair.sort_by_key(|p| p.0);
        pair
    }
}

impl PhysicsHooks for RuntimeCallbacks {
    fn filter_contact_pair(&self, ctx: &PairFilterContext<'_>) -> Option<SolverFlags> {
        let mut combined = Some(SolverFlags::default());
        for (owner, h, other) in
            self.participants(ctx.colliders, ctx.bodies, ctx.collider1, ctx.collider2)
        {
            if let Some((bound, callback)) = self.bindings.get(&owner)
                && *bound == h
                && callback.active.contains(ActiveHooks::FILTER_CONTACT_PAIRS)
            {
                let result = callback.program.filter_contact(h, ctx);
                self.record(
                    owner,
                    other,
                    PhysicsCallbackKind::Contact,
                    result.map_or(-1., |f| f.bits() as f32),
                );
                combined = combined.zip(result).map(|(a, b)| a & b);
            }
        }
        combined
    }

    fn filter_intersection_pair(&self, ctx: &PairFilterContext<'_>) -> bool {
        let mut allowed = true;
        for (owner, h, other) in
            self.participants(ctx.colliders, ctx.bodies, ctx.collider1, ctx.collider2)
        {
            if let Some((bound, callback)) = self.bindings.get(&owner)
                && *bound == h
                && callback
                    .active
                    .contains(ActiveHooks::FILTER_INTERSECTION_PAIR)
            {
                let decision = callback.program.filter_intersection(h, ctx);
                self.record(
                    owner,
                    other,
                    PhysicsCallbackKind::Intersection,
                    u8::from(decision) as f32,
                );
                allowed &= decision;
            }
        }
        allowed
    }

    fn modify_solver_contacts(&self, ctx: &mut ContactModificationContext<'_>) {
        for (owner, h, other) in
            self.participants(ctx.colliders, ctx.bodies, ctx.collider1, ctx.collider2)
        {
            if let Some((bound, callback)) = self.bindings.get(&owner)
                && *bound == h
                && callback
                    .active
                    .contains(ActiveHooks::MODIFY_SOLVER_CONTACTS)
                && let Some(value) = callback.program.modify_contacts(h, ctx)
            {
                self.record(owner, other, PhysicsCallbackKind::Modify, value);
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ContactRules {
    other_membership: Option<u32>,
    contact: Option<ContactMode>,
    intersection: Option<bool>,
    friction: Option<f32>,
    restitution: Option<f32>,
    step_sample: Option<Sample>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum ContactMode {
    Solve,
    Detect,
    Ignore,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Sample {
    Height,
    Speed,
}

pub(super) fn contact_rules(
    _: EntityId,
    args: &serde_json::Value,
) -> Result<ColliderCallback, ErrorReason> {
    let rule: ContactRules = parameters(args)?;
    require(
        rule.friction.is_none_or(|v| v.is_finite() && v >= 0.)
            && rule.restitution.is_none_or(|v| (0. ..=1.).contains(&v)),
    )?;
    let mut active = ActiveHooks::empty();
    active.set(ActiveHooks::FILTER_CONTACT_PAIRS, rule.contact.is_some());
    active.set(
        ActiveHooks::FILTER_INTERSECTION_PAIR,
        rule.intersection.is_some(),
    );
    active.set(
        ActiveHooks::MODIFY_SOLVER_CONTACTS,
        rule.friction.is_some() || rule.restitution.is_some(),
    );
    Ok(ColliderCallback {
        active,
        observe_steps: rule.step_sample.is_some(),
        program: Box::new(rule),
    })
}

impl ContactRules {
    fn applies(
        &self,
        owner: ColliderHandle,
        a: ColliderHandle,
        b: ColliderHandle,
        colliders: &ColliderSet,
    ) -> bool {
        let other = if a == owner {
            b
        } else {
            a
        };
        self.other_membership
            .is_none_or(|m| m & colliders[other].collision_groups().memberships.bits() != 0)
    }

    fn sample(&self, ctx: &PhysicsStepContext<'_>) -> Option<f32> {
        let c = &ctx.world.colliders[ctx.collider];
        match self.step_sample.as_ref()? {
            Sample::Height => Some(c.translation().y),
            Sample::Speed => Some(ctx.world.bodies.get(c.parent()?)?.linvel().length()),
        }
    }
}

impl PhysicsRuntimeCallback for ContactRules {
    fn before_step(&self, ctx: &PhysicsStepContext<'_>) -> Option<f32> {
        self.sample(ctx)
    }

    fn after_step(&self, ctx: &PhysicsStepContext<'_>) -> Option<f32> {
        self.sample(ctx)
    }

    fn filter_contact(
        &self,
        owner: ColliderHandle,
        ctx: &PairFilterContext<'_>,
    ) -> Option<SolverFlags> {
        if self.applies(owner, ctx.collider1, ctx.collider2, ctx.colliders) {
            match self.contact {
                Some(ContactMode::Ignore) => return None,
                Some(ContactMode::Detect) => return Some(SolverFlags::empty()),
                _ => {}
            }
        }
        Some(SolverFlags::default())
    }

    fn filter_intersection(&self, owner: ColliderHandle, ctx: &PairFilterContext<'_>) -> bool {
        !self.applies(owner, ctx.collider1, ctx.collider2, ctx.colliders)
            || self.intersection.unwrap_or(true)
    }

    fn modify_contacts(
        &self,
        owner: ColliderHandle,
        ctx: &mut ContactModificationContext<'_>,
    ) -> Option<f32> {
        if !self.applies(owner, ctx.collider1, ctx.collider2, ctx.colliders) {
            return None;
        }
        let manifold = ctx.rigid_mut()?;
        if let Some(f) = self.friction {
            *manifold.friction = f;
        }
        if let Some(r) = self.restitution {
            *manifold.restitution = r;
        }
        self.restitution.or(self.friction)
    }
}
