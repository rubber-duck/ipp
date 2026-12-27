//! World snapshot contribution. All cross-entity references use durable IDs
//! and all intra-lattice references use piece and particle ordinals.
use super::{
    PhysicsSystem, saved_piece::SavedPiece, system_state::PhysicsSimulation,
    topology::SoftFragments, world_settings::PhysicsWorldSettings,
};
use crate::{
    EntityPersistentId,
    systems::{SystemLoadContext, SystemSaveContext},
};
use rapier3d::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};

#[derive(Serialize, Deserialize)]
struct Snapshot {
    remainder: f64,
    settings: PhysicsWorldSettings,
    soft: Vec<Lattice>,
}

#[derive(Serialize, Deserialize)]
struct Lattice {
    entity: u64,
    revision: u32,
    tracks_plasticity: bool,
    rest: Vec<Vector>,
    original: Vec<(usize, u32)>,
    pieces: Vec<Piece>,
}

#[derive(Serialize, Deserialize)]
struct Piece {
    state: SavedPiece,
    origin: Option<usize>,
    siblings: Vec<usize>,
}

struct LimitedBuffer {
    bytes: Vec<u8>,
    limit: usize,
}

impl Write for LimitedBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit - self.bytes.len() {
            return Err(io::Error::other("physics snapshot exceeds capacity"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl PhysicsSystem {
    pub(super) fn save_solver(&self, ctx: &mut SystemSaveContext<'_>) -> Result<Vec<u8>, String> {
        let mut soft = Vec::new();
        let limit = ctx.max_bytes.saturating_sub(*ctx.bytes);
        if let Some(sim) = &self.simulation {
            for (entity, frag) in &sim.fragments {
                let Some(id) = ctx.ids.get(entity) else {
                    continue;
                };
                let indices: BTreeMap<_, _> = frag
                    .handles
                    .iter()
                    .enumerate()
                    .map(|(i, h)| (h.into_raw_parts(), i))
                    .collect();
                let ordinal = |h: SoftBodyHandle| indices.get(&h.into_raw_parts()).copied();
                let original = frag
                    .original
                    .iter()
                    .map(|&(h, i)| Ok((ordinal(h).ok_or("lost particle owner")?, i)))
                    .collect::<Result<_, String>>()?;
                let mut pieces = Vec::with_capacity(frag.handles.len());
                for &h in &frag.handles {
                    let b = &sim.engine.soft_bodies[h];
                    if b.num_particles() > limit {
                        return Err("physics snapshot exceeds capacity".into());
                    }
                    pieces.push(Piece {
                        state: SavedPiece::capture(b, sim, ctx)?,
                        origin: b.origin().and_then(ordinal),
                        siblings: b.pieces().iter().filter_map(|&s| ordinal(s)).collect(),
                    });
                }
                soft.push(Lattice {
                    entity: id.0,
                    revision: frag.revision,
                    tracks_plasticity: frag.tracks_plasticity,
                    rest: frag.rest.clone(),
                    original,
                    pieces,
                });
            }
        }
        let mut out = LimitedBuffer {
            bytes: Vec::new(),
            limit,
        };
        serde_json::to_writer(
            &mut out,
            &Snapshot {
                remainder: self.remainder,
                settings: self.settings.clone(),
                soft,
            },
        )
        .map_err(|e| e.to_string())?;
        *ctx.bytes += out.bytes.len();
        Ok(out.bytes)
    }

    pub(super) fn load_solver(
        &mut self,
        ctx: &SystemLoadContext<'_, '_>,
        bytes: &[u8],
    ) -> Result<(), String> {
        if bytes.len() > ctx.max_bytes {
            return Err("physics snapshot exceeds capacity".into());
        }
        let snapshot: Snapshot = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if !(0.0..super::update::STEP).contains(&snapshot.remainder) {
            return Err("invalid physics remainder".into());
        }
        let mut sim = Box::<PhysicsSimulation>::default();
        snapshot
            .settings
            .apply(&mut sim.engine)
            .map_err(|e| e.to_string())?;
        self.settings = snapshot.settings;
        self.remainder = snapshot.remainder;
        if snapshot.soft.is_empty() {
            return Ok(());
        }
        self.extensions.configure(&mut sim.engine.narrow_phase);
        let storage = &ctx.world.world.components;
        for &id in ctx.world.world.state.entities.keys() {
            let i = id.index() as usize;
            if let (Some(body), Some(t)) = (storage.physics_rigid_body(i), storage.transform(i))
                && ctx.world.world.state.links.parent(id).is_none()
                && [t.sx, t.sy, t.sz] == [1.; 3]
            {
                sim.sync_body(id, body, t, true);
            }
        }
        for l in snapshot.soft {
            let id = *ctx
                .ids
                .get(&EntityPersistentId(l.entity))
                .ok_or("missing saved lattice owner")?;
            let declaration = storage
                .physics_soft_body(id.index() as usize)
                .ok_or("saved lattice owner lacks a soft body")?;
            let authored =
                super::soft_body::build(&declaration.lattice).map_err(|e| e.to_string())?;
            if sim.fragments.contains_key(&id)
                || l.pieces.is_empty()
                || l.rest != authored.builder.positions
                || l.original.len() != l.rest.len()
            {
                return Err("invalid saved lattice binding".into());
            }
            let mut handles = Vec::with_capacity(l.pieces.len());
            for p in &l.pieces {
                handles.push(p.state.restore(id, &mut sim)?);
            }
            let resolve = |i: usize| handles.get(i).copied().ok_or("invalid saved piece number");
            let original = l
                .original
                .into_iter()
                .map(|(i, v)| {
                    let h = resolve(i)?;
                    if v as usize >= l.pieces[i].state.len() {
                        return Err("invalid saved particle binding");
                    }
                    Ok((h, v))
                })
                .collect::<Result<Vec<_>, _>>()?;
            for (piece, &h) in l.pieces.iter().zip(&handles) {
                let origin = piece.origin.map(resolve).transpose()?;
                let siblings = piece
                    .siblings
                    .iter()
                    .map(|&i| resolve(i))
                    .collect::<Result<Vec<_>, _>>()?;
                if siblings
                    .iter()
                    .map(|h| h.into_raw_parts())
                    .collect::<BTreeSet<_>>()
                    .len()
                    != siblings.len()
                {
                    return Err("duplicate saved soft-body piece".into());
                }
                if origin.is_some() || !siblings.is_empty() {
                    // Keep the solver's shared fracture lineage with fresh handles.
                    let body = &mut sim.engine.soft_bodies[h];
                    let mut native = serde_json::to_value(&*body).map_err(|e| e.to_string())?;
                    native["origin"] = serde_json::json!(origin);
                    native["pieces"] = serde_json::json!(siblings);
                    *body = serde_json::from_value(native).map_err(|e| e.to_string())?;
                }
                piece.state.relink(h, &mut sim, ctx)?;
            }
            sim.fragments.insert(
                id,
                SoftFragments {
                    handles,
                    original,
                    rest: l.rest,
                    tracks_plasticity: l.tracks_plasticity,
                    revision: l.revision,
                },
            );
        }
        self.simulation = Some(sim);
        Ok(())
    }
}
