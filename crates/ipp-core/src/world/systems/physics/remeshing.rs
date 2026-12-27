//! Barycentric refinement of a live triangular or tetrahedral lattice.
use crate::ErrorReason;
use rapier3d::prelude::*;

/// Limits the product of repeated refinement commands on one piece.
const MAX_REFINED_PARTICLES: usize = 65_536;

struct Vertex {
    rest: Vector,
    initial: Vector,
    position: Vector,
    target: Option<Vector>,
    force: Vector,
    velocity: Vector,
    pinned: bool,
    damaged: bool,
    mass: f32,
}

struct Refinement {
    vertices: Vec<Vertex>,
    structural: Vec<[u32; 2]>,
    bend: Vec<[u32; 2]>,
    faces: Vec<[u32; 3]>,
    cells: Vec<[u32; 4]>,
}

// Each incident simplex draws the same mass from all its corners for its
// centroid. This preserves total mass and linear momentum at the interpolated velocity.
impl Refinement {
    fn subdivide<const N: usize>(
        &mut self,
        elements: &[[u32; N]],
    ) -> Result<Vec<[u32; N]>, ErrorReason> {
        let mut incidence = vec![0u32; self.vertices.len()];
        for corners in elements {
            for &i in corners {
                incidence[i as usize] += 1;
            }
        }
        let budget: Vec<_> = self
            .vertices
            .iter()
            .zip(incidence)
            .map(|(p, n)| p.mass * 0.5 / n.max(1) as f32)
            .collect();
        let mut refined = Vec::with_capacity(N * elements.len());
        for corners in elements {
            let share = corners
                .iter()
                .map(|&i| budget[i as usize])
                .fold(f32::INFINITY, f32::min);
            if share <= 0. || !share.is_finite() {
                return Err(ErrorReason::InvalidValue);
            }
            let center = self.vertices.len() as u32;
            let mut vertex = Vertex {
                rest: Vector::ZERO,
                initial: Vector::ZERO,
                position: Vector::ZERO,
                target: None,
                force: Vector::ZERO,
                velocity: Vector::ZERO,
                mass: share * N as f32,
                pinned: true,
                damaged: false,
            };
            for (slot, &i) in corners.iter().enumerate() {
                let v = &mut self.vertices[i as usize];
                v.mass -= share;
                let weight = 1. / N as f32;
                vertex.rest += v.rest * weight;
                vertex.initial += v.initial * weight;
                vertex.position += v.position * weight;
                vertex.velocity += v.velocity * weight;
                vertex.pinned &= v.pinned;
                vertex.damaged |= v.damaged;
                self.structural.push([i, center]);
                // Substitution at each corner preserves the parent simplex's winding.
                let mut child = *corners;
                child[slot] = center;
                refined.push(child);
            }
            self.vertices.push(vertex);
        }
        Ok(refined)
    }
}

/// Builds and initializes the replacement before retiring the old piece. Original particle
/// ordinals remain valid; only element ordinals need a new topology revision.
pub(super) fn refine(
    world: &mut PhysicsWorld,
    handle: SoftBodyHandle,
) -> Result<SoftBodyHandle, ErrorReason> {
    let body = &world.soft_bodies[handle];
    let volumetric = !body.cells().is_empty();
    let count = if volumetric {
        body.cells().len()
    } else {
        body.boundary().len()
    };
    if count == 0 {
        return Err(ErrorReason::InvalidGeometry);
    }
    if body.num_particles().saturating_add(count) > MAX_REFINED_PARTICLES {
        return Err(ErrorReason::Capacity);
    }

    let original_count = body.num_particles();
    let history = super::material_transfer::MaterialTransfer::capture(body)?;
    let dihedrals = body.dihedrals().iter().map(|d| d.vertices).collect();
    let groups: Vec<_> = body
        .clusters()
        .iter()
        .skip(1)
        .map(|c| {
            c.is_live()
                .then(|| (c.particles().to_vec(), c.shape_matching_enabled()))
        })
        .collect();
    let vertices = body
        .particles()
        .iter()
        .map(|p| Vertex {
            rest: p.rest_position(),
            initial: p.initial_rest_position(),
            position: p.position(),
            target: p.kinematic_target(),
            force: p.force(),
            velocity: p.velocity(),
            mass: p.mass(),
            pinned: p.is_pinned(),
            damaged: p.is_damaged(),
        })
        .collect();
    let mut mesh = Refinement {
        vertices,
        structural: Vec::new(),
        bend: Vec::new(),
        faces: Vec::new(),
        cells: Vec::new(),
    };
    for edge in body.edges() {
        match edge.kind {
            SoftBodyEdgeKind::Structural => mesh.structural.push(edge.vertices),
            SoftBodyEdgeKind::Bend => mesh.bend.push(edge.vertices),
        }
    }
    if volumetric {
        let cells: Vec<_> = body.cells().iter().map(|c| c.vertices).collect();
        mesh.cells = mesh.subdivide(&cells)?;
    } else {
        mesh.faces = mesh.subdivide(body.boundary())?;
    }
    let mut builder = SoftBodyBuilder::new(mesh.vertices.iter().map(|v| v.initial).collect())
        .masses(mesh.vertices.iter().map(|v| v.mass).collect())
        .pinned_particles(
            mesh.vertices
                .iter()
                .enumerate()
                .filter_map(|(i, v)| v.pinned.then_some(i as u32)),
        )
        .edges(mesh.structural)
        .dihedrals(dihedrals)
        .bend_edges(mesh.bend)
        .cells(mesh.cells)
        .surface(mesh.faces)
        .user_data(body.user_data)
        .material(*body.material())
        .solver(body.solver())
        .cell_model(body.cell_model())
        .particle_radius(body.particle_radius())
        .particle_settings(*body.particle_settings())
        .volume_preservation(body.volume_preservation_enabled())
        .volume_factor(body.volume_factor())
        .self_contacts(body.meshes().any(|m| m.self_contacts_enabled()))
        .shape_matching(body.cluster(0).is_some_and(|c| c.shape_matching_enabled()));
    for surface in body.meshes() {
        match surface.binding() {
            SoftMeshMapping::Skinned {
                bindings,
            } => {
                let positions = bindings
                    .iter()
                    .map(|b| {
                        body.cells()[b.cell as usize]
                            .vertices
                            .iter()
                            .zip(b.weights)
                            .map(|(&p, w)| mesh.vertices[p as usize].initial * w)
                            .sum()
                    })
                    .collect();
                builder = builder
                    .skin(positions, surface.indices().to_vec())
                    .skin_collision(surface.collision_enabled());
            }
            SoftMeshMapping::Direct {
                particles,
            } if surface.is_wire() => {
                let wire = (0..surface.indices().len())
                    .map(|i| {
                        let e = surface.element(i);
                        [particles[e[0] as usize], particles[e[1] as usize]]
                    })
                    .collect();
                builder = builder.wire(wire);
            }
            _ => {}
        }
    }
    let rest: Vec<_> = mesh.vertices.iter().map(|v| (v.initial, v.rest)).collect();
    let replacement = world.insert_soft_body(builder);
    let refined = &mut world.soft_bodies[replacement];
    if let Err(e) = history.install(refined, original_count, &rest) {
        world.remove_soft_body(replacement);
        return Err(e);
    }
    for group in groups {
        // Retain cluster ordinals across removal and refinement.
        if let Some((vertices, matching)) = group {
            let idx = world
                .add_soft_body_cluster(replacement, &vertices)
                .expect("validated cluster");
            world.soft_bodies[replacement].enable_cluster_shape_matching(idx, matching);
        } else {
            let idx = world
                .add_soft_body_cluster(replacement, &[0])
                .expect("live particle");
            world.remove_soft_body_cluster(replacement, idx);
        }
    }
    let refined = &mut world.soft_bodies[replacement];
    for (i, v) in mesh.vertices.into_iter().enumerate() {
        refined.set_particle_position(i, v.position);
        refined.set_particle_velocity(i, v.velocity);
        if v.pinned {
            refined.set_particle_kinematic_target(i, v.target.unwrap_or(v.position));
        }
        if v.force != Vector::ZERO {
            refined.add_particle_force(i, v.force, false);
        }
        if v.damaged {
            refined.set_particle_damaged(i, true);
        }
    }
    refined.wake_up();
    world.remove_soft_body(handle);
    Ok(replacement)
}
