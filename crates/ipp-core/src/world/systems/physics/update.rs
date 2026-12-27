use super::{PhysicsSystem, soft_body};
use crate::{ComponentValue as C, systems::SystemUpdateContext};
use rapier3d::prelude::RigidBodyType;

pub(super) const STEP: f64 = 1. / 60.;

impl PhysicsSystem {
    pub(super) fn evaluate(&mut self, ctx: &mut SystemUpdateContext<'_, '_>) {
        let dt = ctx.dt();
        let runtime = &mut ctx.world;
        if !self.initialized {
            for (&id, record) in &runtime.world.state.entities {
                for c in [
                    C::PHYSICS_RIGID_BODY,
                    C::PHYSICS_COLLIDER,
                    C::PHYSICS_JOINT,
                    C::PHYSICS_PARTICLE_POINT,
                    C::PHYSICS_CHARACTER_CONTROLLER,
                    C::PHYSICS_POSE_CONTROLLER,
                    C::PHYSICS_VEHICLE_CONTROLLER,
                    C::PHYSICS_SOFT_SKIN,
                    C::PHYSICS_SOFT_BODY,
                ] {
                    if record.input(c).is_some() {
                        self.membership(c).unwrap().insert(id);
                    }
                }
            }
            self.initialized = true;
            self.refresh_soft = true;
            self.refresh_links = true;
        }
        if self.bodies.is_empty()
            && self.soft.is_empty()
            && self.colliders.is_empty()
            && self.simulation.is_none()
        {
            return;
        }
        let sim = self.simulation.get_or_insert_with(|| {
            let mut simulation = Box::<super::system_state::PhysicsSimulation>::default();
            self.settings
                .apply(&mut simulation.engine)
                .expect("validated World settings");
            self.extensions
                .configure(&mut simulation.engine.narrow_phase);
            simulation
        });
        sim.kinematic_targets.clear();
        let storage = &runtime.world.components;
        for &id in &self.bodies {
            let index = id.index() as usize;
            if let Some(t) = storage.transform(index)
                && runtime.world.state.links.parent(id).is_none()
                && [t.sx, t.sy, t.sz] == [1.; 3]
            {
                sim.suspended.remove(&id);
                self.refresh_links |= sim.sync_body(
                    id,
                    storage.physics_rigid_body(index).unwrap(),
                    t,
                    self.changed_bodies.contains(&id),
                );
            } else {
                if sim.suspended.insert(id) {
                    crate::diagnostic!(
                        Warn,
                        "[IPP core] physics body {id:?} suspended: requires a root Transform with unit scale"
                    );
                }
                if sim.bodies.contains_key(&id) {
                    sim.remove_body(id);
                    self.refresh_links = true;
                }
            }
        }
        self.changed_bodies.clear();
        if self.refresh_soft {
            for &id in &self.soft {
                if let std::collections::btree_map::Entry::Vacant(slot) = sim.fragments.entry(id)
                    && let Ok(lattice) = soft_body::build(
                        &storage
                            .physics_soft_body(id.index() as usize)
                            .unwrap()
                            .lattice,
                    )
                {
                    let handle = sim
                        .engine
                        .insert_soft_body(lattice.builder.user_data(u128::from(id.to_bits())));
                    for group in lattice.clusters {
                        sim.engine.add_soft_body_cluster(handle, &group);
                    }
                    slot.insert(super::topology::SoftFragments::new(
                        handle,
                        &sim.engine.soft_bodies[handle],
                    ));
                }
            }
        }

        if self.refresh_links {
            for &id in &self.colliders {
                sim.sync_collider(id, storage, &self.extensions);
            }
            for &id in &self.joints {
                sim.sync_joint(id, storage);
            }
            self.refresh_links = false;
        }
        let total = self.remainder + dt;
        let max_steps = f64::from(super::MAX_PHYSICS_SUBSTEPS);
        let steps = (total / STEP).floor().min(max_steps) as usize;
        self.remainder = if total < (max_steps + 1.) * STEP {
            (total - steps as f64 * STEP).clamp(0., STEP.next_down())
        } else {
            total % STEP
        };
        self.discarded += (total - self.remainder - steps as f64 * STEP).max(0.);

        if steps > 0 {
            sim.writes
                .characters
                .extend(self.characters.iter().map(|&id| {
                    let controller = storage
                        .physics_character_controller(id.index() as usize)
                        .unwrap();
                    (id, controller.into())
                }));
        }

        for step in 1..=steps {
            for &(handle, start, end) in &sim.kinematic_targets {
                let next = if step == steps {
                    end
                } else {
                    start.lerp(&end, step as f32 / steps as f32)
                };
                sim.engine.bodies[handle].set_next_kinematic_position(next);
            }
            sim.drive_poses(&self.poses, &runtime.world.components);
            sim.drive_controllers(&self.vehicles, step == steps, &runtime.world.components);
            sim.events
                .step(&mut sim.engine, &mut sim.callbacks, step as u8);
            while let Ok(tear) = sim.events.tears.try_recv() {
                sim.record_tear(tear, step as u8);
            }
        }
        let refresh_soft = std::mem::take(&mut self.refresh_soft) || steps > 0;
        if refresh_soft {
            for (&id, pieces) in &sim.fragments {
                if !pieces.tracks_plasticity {
                    continue;
                }
                let peaks = super::plasticity::measure(
                    pieces.handles.iter().map(|&h| &sim.engine.soft_bodies[h]),
                );
                sim.writes.plasticity(&runtime.world.components, id, peaks);
            }
        }

        if steps == 0 {
            sim.writes.apply(runtime);
            sim.update_skins(&self.skins, runtime, refresh_soft);
            return;
        }
        for (&id, &h) in &sim.bodies {
            let body = &sim.engine.bodies[h];
            if body.is_fixed() {
                continue;
            }
            let p = body.position();
            if body.body_type() != RigidBodyType::KinematicPositionBased
                || self.characters.contains(&id)
            {
                sim.writes.pose(
                    &runtime.world.components,
                    id,
                    p.translation,
                    Some(p.rotation),
                );
            }
            sim.writes
                .velocity(&runtime.world.components, id, body.linvel(), body.angvel());
        }
        for &id in &self.points {
            let index = id.index() as usize;
            if runtime.world.state.links.parent(id).is_some() {
                continue;
            }
            let d = runtime
                .world
                .components
                .physics_particle_point(index)
                .unwrap();
            if let Some(&(h, i)) = sim
                .fragments
                .get(&d.body)
                .and_then(|f| f.original.get(d.particle as usize))
                && let Some(p) = sim.engine.soft_bodies[h].particles().get(i as usize)
            {
                sim.writes
                    .pose(&runtime.world.components, id, p.position(), None);
            }
        }
        sim.update_skins(&self.skins, runtime, refresh_soft);
        sim.writes.apply(runtime);
    }
}
