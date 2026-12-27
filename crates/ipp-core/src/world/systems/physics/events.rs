use crate::EntityId;
use rapier3d::prelude::*;
use std::{collections::BTreeMap, sync::mpsc};

/// Collision edge from one completed World frame; endpoints identify collider entities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhysicsCollision {
    /// One-based fixed step within the frame.
    pub substep: u8,
    /// Canonically ordered collider entities, including retired generations.
    pub colliders: [EntityId; 2],
    /// True on entry, false on separation.
    pub started: bool,
    /// At least one collider is a sensor.
    pub sensor: bool,
    /// Separation caused by removal.
    pub removed: bool,
}

/// Contact force sampled by Rapier in one fixed step. Vector directions follow collider order.
#[derive(Clone, Debug, PartialEq)]
pub struct PhysicsContactForce {
    /// One-based fixed step within the completed frame.
    pub substep: u8,
    /// Collider entities in Rapier force-vector order.
    pub colliders: [EntityId; 2],
    /// Vector sum of the contact forces in Newtons.
    pub total_force: [f32; 3],
    /// Sum of individual force magnitudes in Newtons.
    pub total_magnitude: f32,
    /// World-space direction of the strongest contact.
    pub strongest_direction: [f32; 3],
    /// Magnitude of the strongest contact in Newtons.
    pub strongest_magnitude: f32,
}

/// Topology change for an ECS body, including all its live pieces after the operation.
#[derive(Clone, Debug, PartialEq)]
pub struct PhysicsTopologyEvent {
    /// True for requested barycentric refinement. False for a fracture.
    pub remeshed: bool,
    /// Authored entity owning all fragments.
    pub body: EntityId,
    /// Zero for ordered edits, otherwise the one-based fixed step.
    pub substep: u8,
    /// Original piece ordinal targeted by this change.
    pub piece: u32,
    /// Body-wide topology revision after this change.
    pub revision: u32,
    /// Number of live fragments, with stable zero-based ordinals.
    pub piece_count: u32,
    /// Particle count summed over all fragments.
    pub particles: u32,
    /// Boundary triangle count summed over all fragments.
    pub faces: u32,
    /// Number of edges reported by Rapier.
    pub torn_edges: u32,
    /// Number of cells reported by Rapier.
    pub torn_cells: u32,
}

pub(super) struct PhysicsEvents {
    collector: ChannelEventCollector,
    edges: mpsc::Receiver<CollisionEvent>,
    forces: mpsc::Receiver<ContactForceEvent>,
    pub(super) tears: mpsc::Receiver<SoftBodyTearEvent>,
    pub(super) frame_forces: Vec<PhysicsContactForce>,
    pub(super) frame_topology: Vec<PhysicsTopologyEvent>,
    retired: BTreeMap<(u32, u32), EntityId>,
    pub(super) frame: Vec<PhysicsCollision>,
}

impl Default for PhysicsEvents {
    fn default() -> Self {
        let (send, edges) = mpsc::channel();
        let (send_forces, forces) = mpsc::channel();
        let (send_tears, tears) = mpsc::channel();
        Self {
            collector: ChannelEventCollector::new(send, send_forces, send_tears),
            forces,
            tears,
            frame_forces: Vec::new(),
            frame_topology: Vec::new(),
            edges,
            retired: Default::default(),
            frame: Vec::new(),
        }
    }
}

impl PhysicsEvents {
    pub(super) fn retire(&mut self, handle: ColliderHandle, entity: EntityId) {
        self.retired.insert(handle.into_raw_parts(), entity);
    }

    pub(super) fn step(
        &mut self,
        world: &mut PhysicsWorld,
        callbacks: &mut super::callbacks::RuntimeCallbacks,
        substep: u8,
    ) {
        callbacks.step(world, &self.collector, substep);
        let entity = |h| {
            world
                .colliders
                .get(h)
                .and_then(|collider| super::system_state::collider_owner(world, collider))
                .or_else(|| self.retired.get(&h.into_raw_parts()).copied())
        };
        let begin = self.frame.len();
        for edge in self.edges.try_iter() {
            if let (Some(a), Some(b)) = (entity(edge.collider1()), entity(edge.collider2())) {
                let mut colliders = [a, b];
                colliders.sort();
                self.frame.push(PhysicsCollision {
                    substep,
                    colliders,
                    started: edge.started(),
                    sensor: edge.sensor(),
                    removed: edge.removed(),
                });
            }
        }
        // Preserve transitions for each pair; independent pairs have a stable order.
        self.frame[begin..].sort_by_key(|event| event.colliders);
        let first = self.frame_forces.len();
        for force in self.forces.try_iter() {
            if let (Some(a), Some(b)) = (entity(force.collider1), entity(force.collider2)) {
                self.frame_forces.push(PhysicsContactForce {
                    substep,
                    colliders: [a, b],
                    total_force: force.total_force.to_array(),
                    total_magnitude: force.total_force_magnitude,
                    strongest_direction: force.max_force_direction.to_array(),
                    strongest_magnitude: force.max_force_magnitude,
                });
            }
        }
        self.frame_forces[first..].sort_by_key(|e| e.colliders);
        self.retired.clear();
    }
}
