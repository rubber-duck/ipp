use super::geometry::{indexed, points, require};
use crate::ErrorReason;
use rapier3d::prelude::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lattice {
    masses: Option<Vec<f32>>,
    #[serde(default, rename = "tensionOnly")]
    tension_only: bool,
    #[serde(rename = "material")]
    constraint_material: Option<ConstraintMaterial>,
    #[serde(rename = "volumeFactor")]
    volume_factor: Option<f32>,
    oriented: Option<bool>,
    wire: Option<Vec<[u32; 2]>>,
    skin: Option<Skin>,
    #[serde(rename = "particleSettings")]
    particle_settings: Option<ParticleSettings>,
    #[serde(default)]
    clusters: Vec<Vec<u32>>,

    vertices: Vec<[f32; 3]>,
    #[serde(default)]
    edges: Vec<[u32; 2]>,
    #[serde(default)]
    bend: Vec<[u32; 2]>,
    #[serde(default)]
    surface: Vec<[u32; 3]>,
    #[serde(default)]
    cells: Vec<[u32; 4]>,
    #[serde(default)]
    pinned: Vec<u32>,
    #[serde(default = "unit_mass")]
    particle_mass: f32,
    #[serde(default = "radius")]
    particle_radius: f32,
    #[serde(default)]
    shape_matching: bool,
    #[serde(default)]
    volume_preservation: bool,
    #[serde(default)]
    self_contacts: bool,
    #[serde(default)]
    dihedrals: Vec<[u32; 4]>,
    #[serde(default = "unit_mass", rename = "gravityScale")]
    gravity_scale: f32,
    plasticity: Option<super::plasticity::Plasticity>,
    fem: Option<ElasticMaterial>,
    elasticity: Option<ElasticMaterial>,
    tearing: Option<Tearing>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ElasticMaterial {
    model: ElasticModel,
    young_modulus: f32,
    poisson_ratio: f32,
    #[serde(default)]
    damping_ratio: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum ElasticModel {
    Corotational,
    NeoHookean,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Tearing {
    strain: Option<f32>,
    force: Option<f32>,
    #[serde(default)]
    smoothing: f32,
    max_tears_per_step: Option<u32>,
    min_piece: Option<u32>,
    interior_strength: Option<f32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Skin {
    vertices: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    #[serde(default)]
    collision: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ParticleSettings {
    linear_damping: Option<f32>,
    can_sleep: Option<bool>,
    dominance: Option<i8>,
    solver_iterations: Option<usize>,
    pgs_iterations: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Softness {
    frequency: f32,
    damping: f32,
}

impl Softness {
    pub fn coefficients(&self) -> Result<SpringCoefficients<f32>, ErrorReason> {
        require(
            [self.frequency, self.damping]
                .iter()
                .all(|v| v.is_finite() && *v >= 0.),
        )?;
        Ok(SpringCoefficients {
            natural_frequency: self.frequency,
            damping_ratio: self.damping,
        })
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ConstraintMaterial {
    edge: Option<Softness>,
    bend: Option<Softness>,
    volume: Option<Softness>,
    shape_matching: Option<Softness>,
    deformation_damping: Option<f32>,
}

impl ConstraintMaterial {
    pub fn apply(self, material: &mut SoftBodyMaterial) -> Result<(), ErrorReason> {
        let m = self;
        for (s, out) in [
            (m.edge, &mut material.edge_softness),
            (m.bend, &mut material.bend_softness),
            (m.volume, &mut material.volume_softness),
            (m.shape_matching, &mut material.shape_matching_softness),
        ] {
            if let Some(s) = s {
                *out = s.coefficients()?;
            }
        }
        if let Some(v) = m.deformation_damping {
            require(v.is_finite() && v >= 0.)?;
            material.deformation_damping = v;
        }
        Ok(())
    }
}

/// Rapier installs shape-matching clusters after assigning the body a handle.
pub(super) struct PreparedLattice {
    pub builder: SoftBodyBuilder,
    pub clusters: Vec<Vec<u32>>,
}

fn unit_mass() -> f32 {
    1.
}

fn radius() -> f32 {
    0.05
}

pub(super) fn build(text: &str) -> Result<PreparedLattice, ErrorReason> {
    let l: Lattice = serde_json::from_str(text).map_err(|_| ErrorReason::InvalidValue)?;
    let n = l.vertices.len();
    require(
        n > 0
            && l.gravity_scale.is_finite()
            && (l.dihedrals.is_empty() || indexed(&l.dihedrals, n))
            && (l.edges.is_empty() || indexed(&l.edges, n))
            && (l.bend.is_empty() || indexed(&l.bend, n))
            && (l.cells.is_empty() || indexed(&l.cells, n))
            && (l.surface.is_empty() || indexed(&l.surface, n))
            && l.pinned.iter().all(|&i| (i as usize) < n)
            && l.particle_mass.is_finite()
            && l.particle_mass > 0.
            && l.particle_radius.is_finite()
            && l.particle_radius > 0.,
    )?;
    let vertices = points(l.vertices)?;
    let mut builder = SoftBodyBuilder::new(vertices).particle_mass(l.particle_mass);
    let mut material = SoftBodyMaterial::default();
    let elastic_cells = match (l.fem, l.elasticity) {
        (Some(_), Some(_)) => return Err(ErrorReason::InvalidValue),
        (Some(material), None) => Some((SoftBodySolver::Fem, material)),
        (None, Some(material)) => Some((SoftBodySolver::Constraints, material)),
        (None, None) => None,
    };
    if let Some(p) = l.plasticity {
        p.apply(&mut material, elastic_cells.is_some())?;
    }
    if let Some((solver, f)) = elastic_cells {
        require(
            !l.cells.is_empty()
                && l.cells.iter().all(|cell| {
                    let [a, b, c, d] = cell.map(|i| builder.positions[i as usize]);
                    let volume = (b - a).cross(c - a).dot(d - a);
                    volume.is_finite() && volume.abs() > f32::MIN_POSITIVE
                })
                && f.young_modulus.is_finite()
                && f.young_modulus > 0.
                && (0. ..0.5).contains(&f.poisson_ratio)
                && f.damping_ratio.is_finite()
                && f.damping_ratio >= 0.,
        )?;
        material.young_modulus = f.young_modulus;
        material.poisson_ratio = f.poisson_ratio;
        material.elastic_damping_ratio = f.damping_ratio;
        builder = builder.solver(solver).cell_model(match f.model {
            ElasticModel::Corotational => SoftBodyCellModel::Corotational,
            ElasticModel::NeoHookean => SoftBodyCellModel::NeoHookean,
        });
    }
    if let Some(t) = l.tearing {
        require(
            t.strain
                .into_iter()
                .chain(t.force)
                .all(|v| v.is_finite() && v > 0.)
                && t.smoothing.is_finite()
                && t.smoothing >= 0.,
        )?;
        if let Some(s) = t.interior_strength {
            require(s.is_finite() && s >= 1.)?;
            material.interior_strength = s;
        }
        material.min_piece = t.min_piece;
        material.tear_strain = t.strain;
        material.tear_force = t.force;
        material.tear_smoothing = t.smoothing;
        if let Some(limit) = t.max_tears_per_step {
            material.max_tears_per_step = limit;
        }
    }
    if let Some(m) = l.constraint_material {
        m.apply(&mut material)?;
    }
    for c in &l.clusters {
        require(
            !c.is_empty()
                && c.iter().all(|&i| (i as usize) < n)
                && c.iter().collect::<std::collections::BTreeSet<_>>().len() == c.len(),
        )?;
    }
    if let Some(m) = l.masses {
        require(m.len() == n && m.iter().all(|v| v.is_finite() && *v > 0.))?;
        builder = builder.masses(m);
    }
    if let Some(w) = l.wire {
        require(indexed(&w, n))?;
        builder = builder.wire(w);
    }
    if let Some(s) = l.skin {
        require(!l.cells.is_empty() && indexed(&s.triangles, s.vertices.len()))?;
        builder = builder
            .skin(points(s.vertices)?, s.triangles)
            .skin_collision(s.collision);
    }
    if let Some(v) = l.volume_factor {
        require(v.is_finite() && v > 0.)?;
        builder = builder.volume_factor(v);
    }
    if let Some(v) = l.oriented {
        builder = builder.oriented(v);
    }
    if let Some(s) = l.particle_settings {
        if let Some(v) = s.linear_damping {
            require(v.is_finite() && v >= 0.)?;
            builder = builder.linear_damping(v);
        }
        if let Some(v) = s.can_sleep {
            builder = builder.can_sleep(v);
        }
        if let Some(v) = s.dominance {
            builder.particle_settings.dominance_group = v;
        }
        if let Some(v) = s.solver_iterations {
            require(v <= 256)?;
            builder = builder.additional_solver_iterations(v);
        }
        if let Some(v) = s.pgs_iterations {
            require(v <= 256)?;
            builder = builder.additional_pgs_iterations(v);
        }
    }
    let builder = builder
        .material(material)
        .edges(l.edges)
        .gravity_scale(l.gravity_scale)
        .dihedrals(l.dihedrals)
        .bend_edges(l.bend)
        .surface(l.surface)
        .cells(l.cells)
        .pinned_particles(l.pinned)
        .particle_radius(l.particle_radius)
        .shape_matching(l.shape_matching)
        .volume_preservation(l.volume_preservation)
        .self_contacts(l.self_contacts);
    Ok(PreparedLattice {
        builder: if l.tension_only {
            builder.tension_only()
        } else {
            builder
        },
        clusters: l.clusters,
    })
}
