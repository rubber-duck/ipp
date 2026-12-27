//! Durable particle, element and material state. Rebuild solver coloring, broad
//! phase geometry and proxies from validated connectivity in the receiving World.
use super::system_state::PhysicsSimulation;
use crate::{
    EntityId, EntityPersistentId,
    systems::{SystemLoadContext, SystemSaveContext},
};
use rapier3d::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Serialize, Deserialize)]
struct Particle {
    position: Vector,
    velocity: Vector,
    rest_position: Vector,
    initial_rest_position: Vector,
    mass: f32,
    inv_mass: f32,
    force: Vector,
    next_position: Option<Vector>,
    damaged: bool,
    split_root: u32,
}

#[derive(Serialize, Deserialize)]
struct Edge {
    vertices: [u32; 2],
    kind: SoftBodyEdgeKind,
    rest_length: f32,
    tension_only: bool,
    softness: Option<SpringCoefficients<f32>>,
    tear_resistance: f32,
    plastic_strain: f32,
    stress: f32,
}

#[derive(Serialize, Deserialize)]
struct Cell {
    vertices: [u32; 4],
    rest_volume: f32,
    inv_rest_matrix: Matrix,
    plastic_stretch: Matrix,
    rotation: Rotation,
    stiffness_scale: f32,
    tear_resistance: f32,
    stress: f32,
}

#[derive(Serialize, Deserialize)]
struct Bend {
    vertices: [u32; 4],
    rest_angle: f32,
    plastic_set: f32,
}

#[derive(Serialize, Deserialize)]
struct Cluster {
    particles: Vec<u32>,
    rotation: Rotation,
    shape_matching: bool,
    shape_matching_target: Option<Pose>,
    prev_shape_matching_target: Option<Pose>,
}

#[derive(Serialize, Deserialize)]
struct Attachment {
    particle: u32,
    entity: u64,
    anchor: Vector,
}

#[derive(Serialize, Deserialize)]
struct Skin {
    bindings: Vec<SoftMeshCellBinding>,
    faces: Vec<[u32; 3]>,
    collides: bool,
}

#[derive(Serialize, Deserialize)]
pub(super) struct SavedPiece {
    particles: Vec<Particle>,
    edges: Vec<Edge>,
    cells: Vec<Cell>,
    dihedrals: Vec<Bend>,
    boundary: Vec<[u32; 3]>,
    material: SoftBodyMaterial,
    particle_settings: SoftBodyParticleSettings,
    solver: SoftBodySolver,
    cell_model: SoftBodyCellModel,
    particle_radius: f32,
    rest_com: Vector,
    volume_factor: f32,
    volume_preservation: bool,
    enabled: bool,
    sleeping: bool,
    topology_version: u32,
    #[serde(default)]
    volumes: Vec<f32>,
    #[serde(default)]
    groups: Vec<Option<Cluster>>,
    #[serde(default)]
    attachments_by_entity: Vec<Attachment>,
    #[serde(default)]
    wire: Vec<[u32; 2]>,
    #[serde(default)]
    skin: Option<Skin>,
    #[serde(default)]
    oriented: Option<bool>,
    #[serde(default)]
    self_contacts: bool,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn indexed<const N: usize>(list: &[u32; N], n: usize) -> bool {
    list.iter()
        .enumerate()
        .all(|(i, &v)| (v as usize) < n && !list[..i].contains(&v))
}

impl SavedPiece {
    pub(super) fn capture(
        body: &SoftBody,
        sim: &PhysicsSimulation,
        ctx: &SystemSaveContext<'_>,
    ) -> Result<Self, String> {
        // Project the pinned Rapier record into the durable vocabulary. Native handles and
        // computed acceleration structures have no place in the snapshot.
        let mut saved: Self =
            serde_json::from_value(serde_json::to_value(body).map_err(err)?).map_err(err)?;
        saved.volumes = body
            .volume_pieces()
            .iter()
            .map(|v| v.rest_volume())
            .collect();
        for cluster in body.clusters() {
            saved.groups.push(if cluster.is_live() {
                Some(
                    serde_json::from_value(serde_json::to_value(cluster).map_err(err)?)
                        .map_err(err)?,
                )
            } else {
                None
            });
        }
        for a in body.particle_attachments() {
            let rigid = sim
                .engine
                .bodies
                .get(a.body)
                .ok_or("missing attachment body")?;
            let entity = ctx
                .ids
                .get(&EntityId::from_bits(rigid.user_data as u64))
                .ok_or("attachment outside snapshot")?
                .0;
            saved.attachments_by_entity.push(Attachment {
                particle: a.particle,
                entity,
                anchor: a.local_anchor,
            });
        }
        for m in body.meshes() {
            saved.self_contacts |= m.self_contacts_enabled();
            saved.oriented = Some(m.is_oriented());
            match m.binding() {
                SoftMeshMapping::Skinned {
                    bindings,
                } => {
                    saved.skin = Some(Skin {
                        bindings: bindings.clone(),
                        faces: m.indices().to_vec(),
                        collides: m.collision_enabled(),
                    })
                }
                SoftMeshMapping::Direct {
                    particles,
                } if m.is_wire() => {
                    saved.wire = (0..m.indices().len())
                        .map(|i| {
                            let e = m.element(i);
                            [particles[e[0] as usize], particles[e[1] as usize]]
                        })
                        .collect();
                }
                _ => {}
            }
        }
        Ok(saved)
    }

    pub(super) fn len(&self) -> usize {
        self.particles.len()
    }

    fn valid_numbers(&self) -> bool {
        let nonnegative = |v: f32| v.is_finite() && v >= 0.;
        let spring = |s: SpringCoefficients<f32>| {
            nonnegative(s.natural_frequency) && nonnegative(s.damping_ratio)
        };
        let pose = |p: Pose| p.translation.is_finite() && p.rotation.is_normalized();
        let m = &self.material;
        self.rest_com.is_finite()
            && self.particle_radius.is_finite()
            && self.volume_factor.is_finite()
            && self.particle_settings.gravity_scale.is_finite()
            && nonnegative(self.particle_settings.linear_damping)
            && [
                m.edge_softness,
                m.bend_softness,
                m.volume_softness,
                m.shape_matching_softness,
            ]
            .into_iter()
            .all(spring)
            && [
                m.young_modulus,
                m.elastic_damping_ratio,
                m.plastic_yield,
                m.plastic_creep,
                m.plastic_max,
                m.deformation_damping,
                m.edge_plastic_yield,
                m.edge_plastic_creep,
                m.edge_plastic_max,
                m.tear_smoothing,
                m.interior_strength,
            ]
            .into_iter()
            .all(nonnegative)
            && (-1.0..0.5).contains(&m.poisson_ratio)
            && [m.tear_strain, m.tear_force]
                .into_iter()
                .flatten()
                .all(nonnegative)
            && self.volumes.iter().all(|x| x.is_finite())
            && self.particles.iter().all(|p| {
                [
                    p.position,
                    p.velocity,
                    p.force,
                    p.rest_position,
                    p.initial_rest_position,
                ]
                .into_iter()
                .all(|v| v.is_finite())
                    && (p.initial_rest_position + self.rest_com).is_finite()
                    && p.next_position.is_none_or(|v| v.is_finite())
                    && p.mass.is_finite()
                    && p.inv_mass.is_finite()
            })
            && self.edges.iter().all(|e| {
                [e.rest_length, e.tear_resistance, e.plastic_strain, e.stress]
                    .iter()
                    .all(|x| x.is_finite())
                    && e.softness.is_none_or(spring)
            })
            && self
                .dihedrals
                .iter()
                .all(|d| d.rest_angle.is_finite() && d.plastic_set.is_finite())
            && self.cells.iter().all(|c| {
                c.plastic_stretch.is_finite()
                    && c.inv_rest_matrix.is_finite()
                    && c.rotation.is_normalized()
                    && [
                        c.rest_volume,
                        c.tear_resistance,
                        c.stiffness_scale,
                        c.stress,
                    ]
                    .iter()
                    .all(|x| x.is_finite())
            })
            && self.groups.iter().flatten().all(|g| {
                g.rotation.is_normalized()
                    && g.shape_matching_target.is_none_or(pose)
                    && g.prev_shape_matching_target.is_none_or(pose)
            })
            && self
                .attachments_by_entity
                .iter()
                .all(|a| a.anchor.is_finite())
            && self.skin.as_ref().is_none_or(|s| {
                s.bindings
                    .iter()
                    .all(|b| b.weights.iter().all(|w| w.is_finite()))
            })
    }

    pub(super) fn restore(
        &self,
        owner: EntityId,
        sim: &mut PhysicsSimulation,
    ) -> Result<SoftBodyHandle, String> {
        let n = self.len();
        if !self.valid_numbers()
            || n == 0
            || self.groups.first().is_none_or(Option::is_none)
            || self
                .particles
                .iter()
                .any(|p| p.mass <= 0. || p.inv_mass < 0.)
            || self
                .edges
                .iter()
                .any(|e| !indexed(&e.vertices, n) || e.rest_length < 0.)
            || self.cells.iter().any(|c| !indexed(&c.vertices, n))
            || self.dihedrals.iter().any(|d| !indexed(&d.vertices, n))
            || self.boundary.iter().any(|f| !indexed(f, n))
            || self.wire.iter().any(|e| !indexed(e, n))
            || self.groups.iter().flatten().any(|c| {
                c.particles.is_empty()
                    || c.particles.iter().any(|&i| i as usize >= n)
                    || c.particles
                        .iter()
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        != c.particles.len()
            })
            || self.particle_settings.additional_solver_iterations > 256
            || self.particle_settings.additional_pgs_iterations > 256
            || self.particle_radius <= 0.
            || self.volume_factor <= 0.
        {
            return Err("invalid saved soft-body topology or settings".into());
        }
        let positions: Vec<_> = self
            .particles
            .iter()
            .map(|p| p.initial_rest_position + self.rest_com)
            .collect();
        let mut b = SoftBodyBuilder::new(positions)
            .user_data(owner.to_bits() as u128)
            .masses(self.particles.iter().map(|p| p.mass).collect())
            .pinned_particles(
                self.particles
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| (p.inv_mass == 0.).then_some(i as u32)),
            )
            .cells(self.cells.iter().map(|c| c.vertices).collect())
            .surface(self.boundary.clone())
            .dihedrals(self.dihedrals.iter().map(|d| d.vertices).collect())
            .material(self.material)
            .solver(self.solver)
            .cell_model(self.cell_model)
            .particle_settings(self.particle_settings)
            .particle_radius(self.particle_radius)
            .volume_preservation(self.volume_preservation)
            .volume_factor(self.volume_factor)
            .wire(self.wire.clone())
            .self_contacts(self.self_contacts);
        b.oriented = self.oriented;
        for e in &self.edges {
            match e.kind {
                SoftBodyEdgeKind::Structural => b.edges.push(e.vertices),
                SoftBodyEdgeKind::Bend => b.bend_edges.push(e.vertices),
            }
        }
        if let Some(skin) = &self.skin {
            if skin.faces.iter().any(|f| !indexed(f, skin.bindings.len())) {
                return Err("invalid saved collision skin".into());
            }
            let mut vertices = Vec::with_capacity(skin.bindings.len());
            for binding in &skin.bindings {
                let c = self
                    .cells
                    .get(binding.cell as usize)
                    .ok_or("invalid skin cell")?;
                vertices.push(
                    c.vertices
                        .iter()
                        .zip(binding.weights)
                        .map(|(&i, w)| b.positions[i as usize] * w)
                        .sum(),
                );
            }
            b = b
                .skin(vertices, skin.faces.clone())
                .skin_collision(skin.collides);
        }
        let world = &mut sim.engine;
        let h = world.insert_soft_body(b);
        for (i, c) in self.groups.iter().enumerate().skip(1) {
            let members = c.as_ref().map_or(&[0u32][..], |g| g.particles.as_slice());
            if world.add_soft_body_cluster(h, members) != Some(i as u32) {
                return Err("invalid saved cluster slot".into());
            }
            if c.is_none() {
                world.remove_soft_body_cluster(h, i as u32);
            }
        }
        let body = &world.soft_bodies[h];
        let mut native = serde_json::to_value(body).map_err(err)?;
        // Copy only typed fields onto records constructed by Rapier, retaining the new
        // colors, collider and proxy handles, cluster ownership, and incidence tables.
        overlay(&mut native["particles"], &self.particles)?;
        overlay(&mut native["edges"], &self.edges)?;
        overlay(&mut native["dihedrals"], &self.dihedrals)?;
        overlay(&mut native["cells"], &self.cells)?;
        native["rest_com"] = json!(self.rest_com);
        native["topology_version"] = json!(self.topology_version);
        native["enabled"] = json!(self.enabled);
        native["sleeping"] = json!(self.sleeping);
        if body.volume_pieces().len() != self.volumes.len() {
            return Err("saved volume pieces disagree with boundary".into());
        }
        for (i, v) in self.volumes.iter().enumerate() {
            native["volume_pieces"][i]["rest_volume"] = json!(v);
        }
        for (i, c) in self.groups.iter().enumerate() {
            if let Some(c) = c {
                let record = &mut native["clusters"][i];
                if record["particles"] != json!(c.particles) {
                    return Err("saved cluster membership disagrees with piece".into());
                }
                record["rotation"] = json!(c.rotation);
                record["shape_matching"] = json!(c.shape_matching);
                record["shape_matching_target"] = json!(c.shape_matching_target);
                record["prev_shape_matching_target"] = json!(c.prev_shape_matching_target);
            }
        }
        if let Some(skin) = &self.skin {
            let mesh = body
                .meshes()
                .find(|m| matches!(m.binding(), SoftMeshMapping::Skinned { .. }))
                .ok_or("could not restore collision skin")?;
            native["clusters"][0]["meshes"][mesh.id().mesh as usize]["binding"] =
                json!(SoftMeshMapping::Skinned {
                    bindings: skin.bindings.clone()
                });
        }
        let body = &mut world.soft_bodies[h];
        *body = serde_json::from_value(native).map_err(err)?;
        Ok(h)
    }

    pub(super) fn relink(
        &self,
        h: SoftBodyHandle,
        sim: &mut PhysicsSimulation,
        ctx: &SystemLoadContext<'_, '_>,
    ) -> Result<(), String> {
        let world = &mut sim.engine;
        let body = &mut world.soft_bodies[h];
        body.set_particle_position(0, self.particles[0].position);
        if let Some(target) = self.particles[0].next_position {
            body.set_particle_kinematic_target(0, target);
        }
        for a in &self.attachments_by_entity {
            let target = ctx
                .ids
                .get(&EntityPersistentId(a.entity))
                .and_then(|id| sim.bodies.get(id))
                .ok_or("invalid saved rigid attachment")?;
            let i = a.particle as usize;
            let p = self
                .particles
                .get(i)
                .ok_or("invalid attached particle")?
                .position;
            body.set_particle_position(
                i,
                world.bodies[*target].position().transform_point(a.anchor),
            );
            body.attach_particle(i, *target, &world.bodies);
            body.set_particle_position(i, p);
            if let Some(target) = self.particles[i].next_position {
                body.set_particle_kinematic_target(i, target);
            }
        }
        Ok(())
    }
}

fn overlay<T: Serialize>(dst: &mut Value, records: &[T]) -> Result<(), String> {
    let slots = dst
        .as_array_mut()
        .ok_or("missing soft-body element table")?;
    if slots.len() != records.len() {
        return Err("saved element count disagrees with rebuilt topology".into());
    }
    for (slot, record) in slots.iter_mut().zip(records) {
        let Value::Object(fields) = serde_json::to_value(record).map_err(err)? else {
            return Err("invalid element".into());
        };
        if let Some(v) = fields.get("vertices")
            && v != &slot["vertices"]
        {
            return Err("saved element order disagrees with topology".into());
        }
        slot.as_object_mut()
            .ok_or("invalid element slot")?
            .extend(fields);
    }
    Ok(())
}
