use super::{PhysicsAction, SoftFragments};
use crate::{EntityId, systems::physics::system_state::PhysicsSimulation};
use rapier3d::prelude::*;

fn insert(sim: &mut PhysicsSimulation, builder: SoftBodyBuilder) -> (EntityId, SoftBodyHandle) {
    let id = EntityId::from_bits(42);
    let handle = sim.engine.insert_soft_body(builder);
    sim.fragments.insert(
        id,
        SoftFragments::new(handle, &sim.engine.soft_bodies[handle]),
    );
    (id, handle)
}

#[test]
fn indexed_tear_preserves_particle_bindings_and_owns_every_fragment() {
    let mut sim = PhysicsSimulation::default();
    let (body, handle) = insert(
        &mut sim,
        SoftBodyBuilder::rope(Vector::ZERO, Vector::X * 10., 11),
    );
    let before: Vec<_> = sim.engine.soft_bodies[handle]
        .particle_positions()
        .collect();
    sim.edit_surface(&PhysicsAction {
        body,
        request_id: 1,
        description: r#"{"kind":"tear","revision":0,"edges":[4]}"#.into(),
    })
    .unwrap();
    let event = &sim.events.frame_topology[0];
    assert_eq!(
        (event.revision, event.piece_count, event.torn_edges),
        (1, 2, 1)
    );
    for (&(piece, i), original) in sim.fragments[&body].original.iter().zip(before) {
        assert_eq!(
            sim.engine.soft_bodies[piece].particle_position(i as usize),
            original
        );
    }
    sim.remove_soft(body);
    assert_eq!(sim.engine.soft_bodies.len(), 0);
}

#[test]
fn refinement_transfers_mass_momentum_and_pins_without_moving_the_surface() {
    let mut sim = PhysicsSimulation::default();
    let (body, handle) = insert(
        &mut sim,
        SoftBodyBuilder::new(vec![Vector::ZERO, Vector::X, Vector::Y])
            .surface(vec![[0, 1, 2]])
            .pinned_particles([0])
            .masses(vec![1., 2., 3.]),
    );
    let initial = &mut sim.engine.soft_bodies[handle];
    initial.set_particle_position(1, Vector::X * 1.25);
    initial.set_particle_velocity(1, Vector::X * 2.);
    initial.set_particle_velocity(2, Vector::Y);
    let momentum = |s: &SoftBody| {
        s.particles()
            .iter()
            .map(|p| p.velocity() * p.mass())
            .sum::<Vector>()
    };
    let p = momentum(initial);
    sim.edit_surface(&PhysicsAction {
        body,
        request_id: 1,
        description: r#"{"kind":"remesh","revision":0}"#.into(),
    })
    .unwrap();
    let refined = &sim.engine.soft_bodies[sim.fragments[&body].handles[0]];
    assert_eq!(refined.num_particles(), 4);
    assert_eq!(refined.boundary().len(), 3);
    assert!(refined.particles()[0].is_pinned());
    assert!(momentum(refined).abs_diff_eq(p, 1e-5));
    assert!((refined.particles().iter().map(|p| p.mass()).sum::<f32>() - 6.).abs() < 1e-5);
    assert!(
        refined
            .particle_position(3)
            .abs_diff_eq((Vector::X * 1.25 + Vector::Y) / 3., 1e-5)
    );
    assert_eq!(sim.engine.soft_bodies.len(), 1);
}

#[test]
fn material_fractures_reach_the_owning_entity_with_their_fixed_substep() {
    let mut sim = PhysicsSimulation::default();
    let width = 6;
    let height = 4;
    let sheet = SoftBodyBuilder::cloth(
        Vector::ZERO,
        Vector::X * 0.2,
        Vector::Z * 0.2,
        width,
        height,
    )
    .pinned_particles((0..height).flat_map(|j| [j as u32, ((width - 1) * height + j) as u32]))
    .tear_strain(0.15);
    let (body, _) = insert(&mut sim, sheet);
    for frame in 1..=120 {
        for i in (width - 1) * height..width * height {
            let fragments = &sim.fragments[&body];
            let (handle, index) = fragments.original[i];
            sim.engine.soft_bodies[handle].set_particle_kinematic_target(
                index as usize,
                fragments.rest[i] + Vector::X * frame as f32 * 0.02,
            );
        }
        sim.events.step(&mut sim.engine, &mut sim.callbacks, 1);
        while let Ok(fracture) = sim.events.tears.try_recv() {
            sim.record_tear(fracture, 1);
        }
        if sim.fragments[&body].handles.len() > 1 {
            break;
        }
    }
    let event = sim
        .events
        .frame_topology
        .last()
        .expect("stretched sheet fractured");
    assert_eq!((event.body, event.substep), (body, 1));
    assert!(!event.remeshed && event.piece_count > 1);
}

#[test]
fn refined_cells_inherit_the_parent_tensor_and_reset_to_original_material() {
    use crate::systems::physics::{remeshing, soft_body};
    let lattice = serde_json::json!({
        "vertices":[[0,0,0],[1,0,0],[0,0,1],[0,1,0],[0.25,0.25,0.25]],
        "cells":[[4,2,1,3],[0,4,1,3],[0,2,4,3],[0,2,1,4]],
        "pinned":[0,1,2,3],"gravityScale":0,
        "fem":{"model":"corotational","youngModulus":500,"poissonRatio":0.3},
        "plasticity":{"cells":{"yield":0.015,"creep":12,"max":0.5}}
    });
    let mut world = PhysicsWorld::default();
    let h = world.insert_soft_body(soft_body::build(&lattice.to_string()).unwrap().builder);
    world.soft_bodies[h].set_particle_kinematic_target(3, Vector::Y + 0.6 * Vector::X);
    for _ in 0..40 {
        world.step();
    }
    let expected: Vec<_> = world.soft_bodies[h]
        .cells()
        .iter()
        .map(|c| c.plastic_stretch())
        .collect();
    assert!(
        expected
            .iter()
            .any(|m| !m.abs_diff_eq(Matrix::IDENTITY, 0.02))
    );
    let replacement = remeshing::refine(&mut world, h).unwrap();
    let refined = &mut world.soft_bodies[replacement];
    assert_eq!(refined.cells().len(), 16);
    for cell in refined.cells() {
        let center = *cell.vertices.iter().max().unwrap() as usize;
        assert_eq!(cell.plastic_stretch(), expected[center - 5]);
    }
    refined.reset_plasticity();
    assert!(
        refined
            .cells()
            .iter()
            .all(|c| c.plastic_stretch() == Matrix::IDENTITY)
    );
}

#[test]
fn yielded_surface_edges_and_attachment_anchors_survive_refinement() {
    use crate::systems::physics::{remeshing, soft_body};
    let mut world = PhysicsWorld::default();
    let h=world.insert_soft_body(soft_body::build(r#"{"vertices":[[0,0,0],[1,0,0],[0,1,0],[1,1,0]],"edges":[[0,1],[0,2],[1,3],[2,3],[1,2]],"surface":[[0,1,2],[1,3,2]],"dihedrals":[[1,2,0,3]],"pinned":[0,1,2],"gravityScale":0,"plasticity":{"edges":{"yield":0.01,"creep":30,"max":0.6}}}"#).unwrap().builder);
    world.soft_bodies[h].set_particle_kinematic_target(1, Vector::X * 1.45);
    for _ in 0..35 {
        world.step();
    }
    let old = world.soft_bodies[h]
        .edges()
        .iter()
        .find(|e| e.vertices == [0, 1])
        .unwrap()
        .plastic_strain();
    assert!(old > 0.1);
    let anchor = world.insert_body(RigidBodyBuilder::fixed());
    world.soft_bodies[h].attach_particle(3, anchor, &world.bodies);
    let replacement = remeshing::refine(&mut world, h).unwrap();
    let refined = &world.soft_bodies[replacement];
    assert_eq!(refined.dihedrals().len(), 1);
    assert_eq!(
        refined
            .edges()
            .iter()
            .find(|e| e.vertices == [0, 1])
            .unwrap()
            .plastic_strain(),
        old
    );
    assert_eq!(refined.particle_attachments()[0].body, anchor);
}
