//! Transfer the constitutive state of a simplex to its centroid subdivision.
//! Rapier 0.36.1 exposes these rest variables through its snapshot codec. Only
//! solver-created records enter this adapter. Handles and connectivity always
//! come from the new, independently constructed piece.
use crate::ErrorReason;
use rapier3d::prelude::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) struct MaterialTransfer {
    edges: BTreeMap<([u32; 2], bool), Value>,
    bends: Vec<Value>,
    cells: Vec<(Matrix, f32, f32)>,
    attachments: Value,
}

fn invalid(_: serde_json::Error) -> ErrorReason {
    ErrorReason::InvalidValue
}

impl MaterialTransfer {
    pub fn capture(body: &SoftBody) -> Result<Self, ErrorReason> {
        let mut edges = BTreeMap::new();
        for e in body.edges() {
            let mut ends = e.vertices;
            ends.sort();
            edges.insert(
                (ends, e.kind == SoftBodyEdgeKind::Bend),
                serde_json::to_value(e).map_err(invalid)?,
            );
        }
        Ok(Self {
            edges,
            bends: body
                .dihedrals()
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<_, _>>()
                .map_err(invalid)?,
            cells: body
                .cells()
                .iter()
                .map(|c| (c.plastic_stretch(), c.tear_resistance, c.stiffness_scale))
                .collect(),
            attachments: serde_json::to_value(body.particle_attachments()).map_err(invalid)?,
        })
    }

    pub fn install(
        &self,
        body: &mut SoftBody,
        original_count: usize,
        rest: &[(Vector, Vector)],
    ) -> Result<(), ErrorReason> {
        let mut snapshot = serde_json::to_value(&*body).map_err(invalid)?;
        snapshot["attachments"] = self.attachments.clone();
        for (i, p) in body.particles().iter().enumerate() {
            let (initial, flowed) = rest[i];
            snapshot["particles"][i]["rest_position"] =
                json!(p.initial_rest_position() + (flowed - initial));
        }
        for (i, e) in body.edges().iter().enumerate() {
            let mut ends = e.vertices;
            ends.sort();
            let record = &mut snapshot["edges"][i];
            if let Some(old) = self.edges.get(&(ends, e.kind == SoftBodyEdgeKind::Bend)) {
                for key in [
                    "rest_length",
                    "plastic_strain",
                    "softness",
                    "tear_resistance",
                    "tension_only",
                ] {
                    record[key] = old.get(key).ok_or(ErrorReason::InvalidValue)?.clone();
                }
            } else {
                let [a, b] = ends.map(|i| rest[i as usize]);
                let length = a.1.distance(b.1);
                if e.rest_length > f32::EPSILON && length > f32::EPSILON {
                    record["plastic_strain"] = json!(length / e.rest_length - 1.);
                    record["rest_length"] = json!(length);
                }
            }
        }
        for (i, old) in self.bends.iter().enumerate() {
            for key in ["rest_angle", "plastic_set"] {
                snapshot["dihedrals"][i][key] =
                    old.get(key).ok_or(ErrorReason::InvalidValue)?.clone();
            }
        }
        for (i, c) in body.cells().iter().enumerate() {
            // Each new tetrahedron contains exactly one centroid, appended in parent order.
            let center = *c
                .vertices
                .iter()
                .max()
                .ok_or(ErrorReason::InvalidGeometry)? as usize;
            let parent = center
                .checked_sub(original_count)
                .and_then(|p| self.cells.get(p))
                .ok_or(ErrorReason::InvalidGeometry)?;
            let [a, b, d, e] = c.vertices.map(|p| rest[p as usize].0);
            let dm = parent.0 * Matrix::from_cols(b - a, d - a, e - a);
            let volume = dm.determinant() / 6.;
            if !volume.is_finite() || volume.abs() <= f32::MIN_POSITIVE {
                return Err(ErrorReason::InvalidGeometry);
            }
            let record = &mut snapshot["cells"][i];
            record["plastic_stretch"] = json!(parent.0);
            record["rest_volume"] = json!(volume);
            record["inv_rest_matrix"] = json!(dm.inverse());
            record["tear_resistance"] = json!(parent.1);
            record["stiffness_scale"] = json!(parent.2);
        }
        *body = serde_json::from_value(snapshot).map_err(invalid)?;
        Ok(())
    }
}
