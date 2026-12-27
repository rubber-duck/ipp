use super::system_state::PhysicsSimulation;
use crate::{ComponentValue as C, EntityId, systems::*};
use std::collections::BTreeSet;

/// One solver and its lifecycle-maintained entity sets per selected World.
#[derive(Default)]
pub struct PhysicsSystem {
    pub(super) extensions: std::sync::Arc<super::PhysicsExtensions>,
    receipts: Vec<super::PhysicsActionReceipt>,
    pub(super) settings: super::world_settings::PhysicsWorldSettings,
    pub(super) simulation: Option<Box<PhysicsSimulation>>,
    pub(super) bodies: BTreeSet<EntityId>,
    pub(super) changed_bodies: BTreeSet<EntityId>,
    pub(super) colliders: BTreeSet<EntityId>,
    pub(super) joints: BTreeSet<EntityId>,
    pub(super) points: BTreeSet<EntityId>,
    pub(super) characters: BTreeSet<EntityId>,
    pub(super) poses: BTreeSet<EntityId>,
    pub(super) vehicles: BTreeSet<EntityId>,
    pub(super) skins: BTreeSet<EntityId>,
    pub(super) soft: BTreeSet<EntityId>,
    pub(super) initialized: bool,
    pub(super) refresh_links: bool,
    /// Solver edits can change geometry even when no fixed step is due.
    pub(super) refresh_soft: bool,
    pub(super) remainder: f64,
    pub(super) discarded: f64,
}

impl PhysicsSystem {
    /// Stable World selection identifier.
    pub const ID: SystemId = SystemId("ipp.physics");

    pub(super) fn membership(&mut self, c: u16) -> Option<&mut BTreeSet<EntityId>> {
        match c {
            C::PHYSICS_RIGID_BODY => Some(&mut self.bodies),
            C::PHYSICS_COLLIDER => Some(&mut self.colliders),
            C::PHYSICS_JOINT => Some(&mut self.joints),
            C::PHYSICS_PARTICLE_POINT => Some(&mut self.points),
            C::PHYSICS_CHARACTER_CONTROLLER => Some(&mut self.characters),
            C::PHYSICS_POSE_CONTROLLER => Some(&mut self.poses),
            C::PHYSICS_VEHICLE_CONTROLLER => Some(&mut self.vehicles),
            C::PHYSICS_SOFT_SKIN => Some(&mut self.skins),
            C::PHYSICS_SOFT_BODY => Some(&mut self.soft),
            _ => None,
        }
    }

    /// Simulation seconds discarded at the per-frame catch-up limit.
    pub fn discarded_time(&self) -> f64 {
        self.discarded
    }
}

/// Registers the headless evaluator and its authored component surface.
#[derive(Default)]
pub struct PhysicsSystemFactory {
    extensions: std::sync::Arc<super::PhysicsExtensions>,
}

impl PhysicsSystemFactory {
    pub(in crate::world) fn with_extensions(extensions: super::PhysicsExtensions) -> Self {
        Self {
            extensions: std::sync::Arc::new(extensions),
        }
    }
}

crate::systems::composition::system_factory! {
    PhysicsSystemFactory for PhysicsSystem {
        capabilities {
            components [
                PHYSICS_RIGID_BODY, PHYSICS_PARTICLE_POINT, PHYSICS_COLLIDER, PHYSICS_JOINT,
                PHYSICS_CHARACTER_CONTROLLER, PHYSICS_VEHICLE_CONTROLLER, PHYSICS_SOFT_SKIN,
                PHYSICS_POSE_CONTROLLER,
            ] requires crate::systems::hierarchy::HierarchySystem::ID;
            components [PHYSICS_SOFT_BODY];
            operations [Physics];
        }

        dependencies: &[
            SystemDependency::After(crate::systems::animation::AnimationSystem::ID),
            SystemDependency::After(crate::systems::constraints::ConstraintSystem::ID),
            SystemDependency::After(crate::systems::skeleton::SkeletonSystem::ID),
        ];

        create(self, _context) => PhysicsSystem {
            extensions: self.extensions.clone(),
            ..Default::default()
        }
    }
}

impl System for PhysicsSystem {
    fn validate_commit(&self, context: &SystemCommitContext<'_>) -> Result<(), crate::ErrorReason> {
        for (entity, component) in context.changed_components() {
            if component == C::PHYSICS_COLLIDER
                && let Some(C::PhysicsCollider(collider)) =
                    context
                        .staged
                        .input_value(&context.world_data.components, entity, component)
            {
                drop(collider.build(entity, &self.extensions)?);
            }
            if matches!(component, C::SKIN | C::PHYSICS_SOFT_SKIN)
                && let Some(record) = context.staged.entities.get(&entity)
                && record.input(C::SKIN).is_some()
                && record.input(C::PHYSICS_SOFT_SKIN).is_some()
            {
                return Err(crate::ErrorReason::InvalidValue);
            }
            if matches!(component, C::PHYSICS_RIGID_BODY | C::PHYSICS_PARTICLE_POINT)
                && let Some(record) = context.staged.entities.get(&entity)
                && record.input(C::PHYSICS_RIGID_BODY).is_some()
                && record.input(C::PHYSICS_PARTICLE_POINT).is_some()
            {
                return Err(crate::ErrorReason::InvalidValue);
            }
        }
        Ok(())
    }

    fn command(
        &mut self,
        ctx: &mut SystemCommandContext<'_>,
        session: u64,
        command: &dyn std::any::Any,
    ) -> Result<(), crate::ErrorReason> {
        let action = command
            .downcast_ref::<super::PhysicsAction>()
            .ok_or(crate::ErrorReason::InvalidValue)?;
        let op: super::actions::Operation = serde_json::from_str(&action.description)
            .map_err(|_| crate::ErrorReason::InvalidValue)?;
        let (revision, count) = match op {
            super::actions::Operation::World {
                settings,
            } => {
                if action.body.to_bits() != 0 {
                    return Err(crate::ErrorReason::InvalidEntity);
                }
                if let Some(sim) = self.simulation.as_mut() {
                    settings.apply(&mut sim.engine)?;
                } else {
                    settings.apply(&mut rapier3d::prelude::PhysicsWorld::default())?;
                }
                self.settings = *settings;
                (0, 0)
            }
            op => {
                let sim = self
                    .simulation
                    .as_mut()
                    .ok_or(crate::ErrorReason::InvalidEntity)?;
                sim.apply_action(action, op, &mut ctx.world)?
            }
        };
        if count > 0 {
            self.refresh_soft = true;
            self.refresh_links = true;
        }
        self.receipts.push(super::PhysicsActionReceipt {
            session,
            request: action.request_id,
            revision,
            pieces: count,
        });
        Ok(())
    }

    fn before_commit(&mut self, ctx: &mut SystemCommitContext<'_>) {
        for (id, c) in ctx.changed_components() {
            self.refresh_soft |= matches!(c, C::PHYSICS_SOFT_BODY | C::PHYSICS_SOFT_SKIN);
            let retained = ctx.retains_component(id, c);
            if let Some(s) = self.simulation.as_mut() {
                match c {
                    C::PHYSICS_RIGID_BODY if !retained => {
                        s.forget_body(id);
                        self.refresh_links = true;
                    }
                    C::PHYSICS_COLLIDER => {
                        s.remove_collider(id);
                        self.refresh_links = true;
                    }
                    C::PHYSICS_JOINT => {
                        s.remove_joint(id);
                        self.refresh_links = true;
                    }
                    C::PHYSICS_CHARACTER_CONTROLLER => {
                        s.character_drives.remove(&id);
                        s.character_reports.remove(&id);
                    }
                    C::PHYSICS_POSE_CONTROLLER if !retained => {
                        s.pose_drives.remove(&id);
                    }
                    C::PHYSICS_VEHICLE_CONTROLLER if !retained => {
                        s.vehicles.remove(&id);
                    }
                    C::PHYSICS_SOFT_BODY => {
                        s.remove_soft(id);
                        self.refresh_links = true;
                    }
                    _ => {}
                }
            }
            if !retained && let Some(set) = self.membership(c) {
                set.remove(&id);
            }
        }
    }

    fn after_commit(&mut self, ctx: &mut SystemCommitContext<'_>) {
        for (id, c) in ctx.changed_components() {
            if c == C::PHYSICS_RIGID_BODY {
                self.changed_bodies.insert(id);
            }
            if let Some(set) = self.membership(c)
                && ctx
                    .staged
                    .entities
                    .get(&id)
                    .and_then(|e| e.input(c))
                    .is_some()
            {
                set.insert(id);
            }
        }
    }

    fn update(&mut self, ctx: &mut SystemUpdateContext<'_, '_>) {
        self.evaluate(ctx);
    }

    fn finish_update(
        &mut self,
        _: &mut SystemUpdateContext<'_, '_>,
        report: &mut crate::WorldUpdateReport,
    ) {
        report.physics_edits.append(&mut self.receipts);
        if let Some(sim) = self.simulation.as_mut() {
            report.physics_callbacks.append(&mut sim.callbacks.frame);
            report.physics_forces.append(&mut sim.events.frame_forces);
            report
                .physics_topology
                .append(&mut sim.events.frame_topology);
            report.physics_collisions.append(&mut sim.events.frame);
        }
    }

    fn save_persistent_state(
        &self,
        ctx: &mut SystemSaveContext<'_>,
    ) -> Result<Option<Vec<u8>>, String> {
        self.save_solver(ctx).map(Some)
    }

    fn load_persistent_state(
        &mut self,
        ctx: &mut SystemLoadContext<'_, '_>,
        state: Option<&Vec<u8>>,
    ) -> Result<(), String> {
        // Resolve every saved name against the receiving Host before publishing the restored World.
        for &id in ctx.world.world.state.entities.keys() {
            if let Some(collider) = ctx
                .world
                .world
                .components
                .physics_collider(id.index() as usize)
            {
                drop(
                    collider
                        .build(id, &self.extensions)
                        .map_err(|e| e.to_string())?,
                );
            }
        }

        if let Some(bytes) = state {
            self.load_solver(ctx, bytes)?;
        }
        Ok(())
    }
}
