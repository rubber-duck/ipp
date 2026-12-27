//! Plastic flow of edges, bending angles and elastic cells.
use super::geometry::require;
use crate::ErrorReason;
use rapier3d::prelude::*;
use serde::Deserialize;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plasticity {
    edges: Option<EdgeFlow>,
    cells: Option<Flow>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct EdgeFlow {
    #[serde(rename = "yield")]
    threshold: f32,
    creep: f32,
    max: f32,
    direction: Option<Direction>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Direction {
    Both,
    Compression,
    Tension,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Flow {
    #[serde(rename = "yield")]
    threshold: f32,
    creep: f32,
    max: f32,
}

impl Flow {
    fn validate(&self) -> Result<(), ErrorReason> {
        require(
            [self.threshold, self.creep, self.max]
                .iter()
                .all(|v| v.is_finite() && *v >= 0.),
        )
    }
}

impl Plasticity {
    pub fn apply(
        self,
        material: &mut SoftBodyMaterial,
        elastic_cells: bool,
    ) -> Result<(), ErrorReason> {
        if let Some(edge) = self.edges {
            Flow {
                threshold: edge.threshold,
                creep: edge.creep,
                max: edge.max,
            }
            .validate()?;
            material.edge_plastic_yield = edge.threshold;
            material.edge_plastic_creep = edge.creep;
            material.edge_plastic_max = edge.max;
            material.edge_plastic_flow = match edge.direction.unwrap_or(Direction::Both) {
                Direction::Both => SoftEdgePlasticFlow::Both,
                Direction::Compression => SoftEdgePlasticFlow::Compression,
                Direction::Tension => SoftEdgePlasticFlow::Tension,
            };
        }
        if let Some(cell) = self.cells {
            require(elastic_cells)?;
            cell.validate()?;
            material.plastic_yield = cell.threshold;
            material.plastic_creep = cell.creep;
            material.plastic_max = cell.max;
        }
        Ok(())
    }
}

pub(super) fn measure<'a>(pieces: impl Iterator<Item = &'a SoftBody>) -> [f32; 3] {
    let mut peaks = [0f32; 3];
    for body in pieces {
        for edge in body.edges() {
            peaks[0] = peaks[0].max(edge.plastic_strain().abs());
        }
        for bend in body.dihedrals() {
            peaks[1] = peaks[1].max(bend.plastic_set().abs());
        }
        for cell in body.cells() {
            let delta = cell.plastic_stretch() - Matrix::IDENTITY;
            let norm = delta
                .to_cols_array()
                .iter()
                .map(|x| x * x)
                .sum::<f32>()
                .sqrt();
            peaks[2] = peaks[2].max(norm);
        }
    }
    peaks
}
