use super::{events::PhysicsTopologyEvent, geometry, system_state::PhysicsSimulation};
use crate::{EntityId, ErrorReason};
use rapier3d::prelude::*;
use serde::Deserialize;

/// An ordered physics operation addressed to a World or a same-World entity.
#[derive(Debug, PartialEq, Clone)]
pub struct PhysicsAction {
    /// Host-assigned request identity from ordered World admission.
    pub request_id: u64,
    /// Generation-bearing target. World settings use the World sentinel.
    pub body: EntityId,
    /// Bounded JSON operation decoded by the Physics System.
    pub description: String,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Edit {
    ResetPlasticity,
    SetPlasticity {
        material: Option<super::plasticity::Plasticity>,
    },
    ParticlePin {
        local: Option<super::actions::LocalParticle>,
        particle: usize,
        target: Option<[f32; 3]>,
    },
    Remesh {
        #[serde(default)]
        piece: usize,
        revision: u32,
    },
    Cut {
        #[serde(default)]
        piece: usize,
        blade: [[f32; 3]; 3],
    },
    Tear {
        #[serde(default)]
        piece: usize,
        revision: u32,
        #[serde(default)]
        edges: Vec<u32>,
        #[serde(default)]
        cells: Vec<u32>,
    },
}

pub(super) struct SoftFragments {
    pub handles: Vec<SoftBodyHandle>,
    pub original: Vec<(SoftBodyHandle, u32)>,
    pub rest: Vec<Vector>,
    pub tracks_plasticity: bool,
    pub(super) revision: u32,
}

impl SoftFragments {
    pub fn new(handle: SoftBodyHandle, body: &SoftBody) -> Self {
        Self {
            handles: vec![handle],
            original: (0..body.num_particles() as u32)
                .map(|i| (handle, i))
                .collect(),
            rest: body.particle_positions().collect(),
            tracks_plasticity: body.material().edge_plastic_yield > 0.
                || body.material().plastic_yield > 0.,
            revision: 0,
        }
    }
}

impl PhysicsSimulation {
    #[cfg(test)]
    pub(super) fn edit_surface(&mut self, action: &PhysicsAction) -> Result<(), ErrorReason> {
        let edit: Edit =
            serde_json::from_str(&action.description).map_err(|_| ErrorReason::InvalidValue)?;
        self.edit_surface_parsed(action, edit)
    }

    pub(super) fn edit_surface_parsed(
        &mut self,
        action: &PhysicsAction,
        edit: Edit,
    ) -> Result<(), ErrorReason> {
        let fragments = self
            .fragments
            .get(&action.body)
            .ok_or(ErrorReason::InvalidEntity)?;
        let handle = |i: usize| {
            fragments
                .handles
                .get(i)
                .copied()
                .ok_or(ErrorReason::InvalidValue)
        };
        let event = match edit {
            Edit::SetPlasticity {
                material,
            } => {
                let mut replacements = Vec::with_capacity(fragments.handles.len());
                for &h in &fragments.handles {
                    let body = &self.engine.soft_bodies[h];
                    let mut next = *body.material();
                    next.edge_plastic_yield = 0.;
                    next.plastic_yield = 0.;
                    if let Some(p) = material.clone() {
                        p.apply(
                            &mut next,
                            !body.cells().is_empty()
                                && body.cell_model() != SoftBodyCellModel::Volume,
                        )?;
                    }
                    replacements.push((h, next));
                }
                for (h, next) in replacements {
                    let body = &mut self.engine.soft_bodies[h];
                    body.set_material(next);
                    body.wake_up();
                }
                self.fragments
                    .get_mut(&action.body)
                    .expect("validated owner")
                    .tracks_plasticity |= material.is_some();
                return Ok(());
            }
            Edit::ResetPlasticity => {
                for &h in &fragments.handles {
                    let body = &mut self.engine.soft_bodies[h];
                    body.reset_plasticity();
                    body.wake_up();
                }
                return Ok(());
            }
            Edit::ParticlePin {
                local,
                particle,
                target,
            } => {
                let (h, index) = self.particle(action.body, particle, local)?;
                let target = target.map(geometry::vector).transpose()?;
                let body = &mut self.engine.soft_bodies[h];
                body.set_particle_pinned(index, target.is_some());
                if let Some(position) = target {
                    body.set_particle_kinematic_target(index, position);
                }
                body.wake_up();
                return Ok(());
            }
            Edit::Remesh {
                piece,
                revision,
            } => {
                geometry::require(fragments.revision == revision)?;
                let old = handle(piece)?;
                let colliders: Vec<_> = self.engine.soft_bodies[old]
                    .meshes()
                    .map(|m| m.collider())
                    .collect();
                let new = super::remeshing::refine(&mut self.engine, old)?;
                for collider in colliders {
                    self.events.retire(collider, action.body);
                }
                let fragments = self
                    .fragments
                    .get_mut(&action.body)
                    .expect("validated lattice");
                fragments.handles[piece] = new;
                for (h, _) in &mut fragments.original {
                    if *h == old {
                        *h = new;
                    }
                }
                self.publish_topology(action.body, piece, 0, None);
                return Ok(());
            }
            Edit::Cut {
                piece,
                blade,
            } => {
                let [a, b, c] = blade;
                let blade = [
                    geometry::vector(a)?,
                    geometry::vector(b)?,
                    geometry::vector(c)?,
                ];
                geometry::require(
                    (blade[1] - blade[0])
                        .cross(blade[2] - blade[0])
                        .try_normalize()
                        .is_some(),
                )?;
                self.engine.cut_soft_body(handle(piece)?, &blade)
            }
            Edit::Tear {
                piece,
                revision,
                edges,
                cells,
            } => {
                let handle = handle(piece)?;
                let body = &self.engine.soft_bodies[handle];
                geometry::require(
                    revision == fragments.revision
                        && edges.iter().all(|&e| (e as usize) < body.edges().len())
                        && cells.iter().all(|&c| (c as usize) < body.cells().len()),
                )?;
                self.engine.tear_soft_body(handle, &edges, &cells)
            }
        }
        .ok_or(ErrorReason::InvalidValue)?;
        self.record_tear(event, 0);
        Ok(())
    }

    pub(super) fn record_tear(&mut self, event: SoftBodyTearEvent, substep: u8) {
        let Some((&body, fragments, piece)) =
            self.fragments.iter_mut().find_map(|(id, fragments)| {
                let index = fragments
                    .handles
                    .iter()
                    .position(|h| *h == event.soft_body)?;
                Some((id, fragments, index))
            })
        else {
            return;
        };
        if !event.pieces.is_empty() {
            for particle in &mut fragments.original {
                if particle.0 == event.soft_body {
                    *particle = event
                        .particle_destination(particle.1)
                        .expect("Rapier maps every original particle to a piece");
                }
            }
            fragments
                .handles
                .extend(event.pieces.iter().skip(1).map(|p| p.soft_body));
        }
        self.publish_topology(
            body,
            piece,
            substep,
            Some((event.torn_edges.len() as u32, event.torn_cells.len() as u32)),
        );
    }

    fn publish_topology(
        &mut self,
        body: EntityId,
        piece: usize,
        substep: u8,
        fracture: Option<(u32, u32)>,
    ) {
        let fragments = self.fragments.get_mut(&body).expect("live topology");
        fragments.revision += 1;
        let pieces = || {
            fragments
                .handles
                .iter()
                .map(|&h| &self.engine.soft_bodies[h])
        };
        self.events.frame_topology.push(PhysicsTopologyEvent {
            body,
            piece: piece as u32,
            revision: fragments.revision,
            substep,
            piece_count: fragments.handles.len() as u32,
            particles: pieces().map(|p| p.num_particles() as u32).sum(),
            faces: pieces().map(|p| p.boundary().len() as u32).sum(),
            remeshed: fracture.is_none(),
            torn_edges: fracture.map_or(0, |v| v.0),
            torn_cells: fracture.map_or(0, |v| v.1),
        });
    }
}

#[cfg(test)]
#[path = "topology_tests.rs"]
mod tests;

/// Correlated result of an ordered physics action. Soft targets report their topology after the action.
#[derive(Clone, Debug, PartialEq)]
pub struct PhysicsActionReceipt {
    /// Admitting World session.
    pub session: u64,
    /// Host-assigned request identity.
    pub request: u64,
    /// Current topology revision immediately after this request.
    pub revision: u32,
    /// Number of live solver pieces.
    pub pieces: u32,
}
