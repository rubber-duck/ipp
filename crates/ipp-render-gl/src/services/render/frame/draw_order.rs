//! Frame-local material ordering. Fingerprints affect ordering only, never draw
//! merging or upload elision: a hash collision cannot change submitted state.

use super::super::outputs::scene::SceneOutputSurface;
use super::super::outputs::scene::{SceneDebug as DebugRenderItem, SceneItem as RenderItem};
use super::super::{
    lighting::selection::PreparedLighting,
    materials::{custom_material::PreparedCustomMaterial, shader::RenderShaderConfig},
};
use super::scratch::{RenderDraw, RenderDrawIndex};
use std::{
    collections::{BTreeMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
};

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::services::render) struct RenderMaterialKey {
    shader: u64,
    variant: u32,
    recipe: u32,
    values: u64,
}

pub(in crate::services::render) fn builtin_config(
    item: &ipp_core::RenderItem,
    shadow: bool,
) -> RenderShaderConfig {
    let config = RenderShaderConfig::new(item.texture.is_some(), item.texture_weights)
        .with_solid_fallback(item.solid_fallback);
    let config = if item.pbr.is_some() {
        config.with_lighting(shadow, item.normals)
    } else {
        config
    };
    config
        .with_skinning(item.skinned)
        .with_mesh_pose(item.pose.is_some())
        .with_particles(
            item.particle.is_some(),
            item.particle.is_some_and(|p| p.sprite),
        )
}

fn material_key(
    item: &ipp_core::RenderItem,
    custom: Option<&PreparedCustomMaterial>,
    shadow: bool,
) -> RenderMaterialKey {
    let mut hash = DefaultHasher::new();
    if let Some(custom) = custom {
        custom.words.hash(&mut hash);
        for (_, texture) in &custom.textures {
            texture.to_u64().hash(&mut hash);
        }
        custom.material.alpha_mode.hash(&mut hash);
        custom.material.alpha_cutoff.to_bits().hash(&mut hash);
        custom.material.receives_shadows.hash(&mut hash);
        return RenderMaterialKey {
            shader: custom.key.asset,
            variant: custom.key.variant,
            recipe: custom.key.config.recipe_bits() | (u32::from(custom.key.lit) << 12),
            values: hash.finish(),
        };
    }
    for value in [item.material.r, item.material.g, item.material.b] {
        value.to_bits().hash(&mut hash);
    }
    if let Some(pbr) = item.pbr {
        pbr.metallic.to_bits().hash(&mut hash);
        pbr.roughness.to_bits().hash(&mut hash);
        pbr.receive_shadows.hash(&mut hash);
    }
    item.texture.map(|t| (t.asset, t.variant)).hash(&mut hash);
    RenderMaterialKey {
        recipe: builtin_config(item, shadow).recipe_bits(),
        values: hash.finish(),
        ..Default::default()
    }
}

fn depth(item: &RenderItem<'_>, view_projection: &[f32; 16]) -> f64 {
    // Clip Z is affine and monotonic in view depth for both supported projections.
    f64::from(view_projection[2]) * f64::from(item.model[12])
        + f64::from(view_projection[6]) * f64::from(item.model[13])
        + f64::from(view_projection[10]) * f64::from(item.model[14])
        + f64::from(view_projection[14])
}

/// A resolved custom shader supplies its own alpha mode. The baked Plot
/// multiplier only applies to the built-in path, including fallback.
pub(super) fn blended(item: &RenderItem<'_>, custom: Option<&PreparedCustomMaterial>) -> bool {
    custom.map_or_else(
        || {
            item.derived
                .is_some_and(|(_, mesh)| mesh.geometry.meshes[mesh.mesh_index].color[3] < 1.0)
        },
        |custom| custom.material.alpha_mode == 2,
    )
}

// A raised rear panel can have a nearer centre than the front panel.
// Parallel flat siblings that overlap should be compared on the same ray.
// Use their mean projected centre and intersect the orthographic
// view direction there. Keep a single scalar sort key for the whole stream.
fn flat_stack_depths(draws: &mut [RenderDraw], surfaces: &[SceneOutputSurface], vp: &[f32; 16]) {
    if draws.len() < 2 || vp[3] != 0.0 || vp[7] != 0.0 || vp[11] != 0.0 {
        return;
    }
    let surface = |draw: &RenderDraw| {
        let RenderDrawIndex::Surface(index) = draw.index else {
            unreachable!()
        };
        &surfaces[index]
    };
    let group = |draw: &RenderDraw| {
        let s = surface(draw);
        (
            s.geometry.component(),
            s.entity.world,
            s.extent.map(f32::to_bits),
            [0, 1, 2, 4, 5, 6, 8, 9, 10].map(|i| s.model[i].to_bits()),
        )
    };
    draws.sort_unstable_by_key(group);
    for stack in draws.chunk_by_mut(|a, b| group(a) == group(b)) {
        let base = surface(&stack[0]);
        if stack.len() < 2 || base.geometry.component() != ipp_core::ComponentValue::FLAT_SURFACE {
            continue;
        }
        let view = [2, 6, 10].map(|i| f64::from(vp[i]));
        let local = base.placement.inverse_vector(view);
        if local[2] == 0.0 {
            continue;
        }

        // Project each centre along the viewing ray onto the base plane.
        // On this plane all footprints have identical, axis-aligned extents.
        let projected = |draw: &RenderDraw| {
            let [x, y, z] = base
                .placement
                .inverse_point(surface(draw).placement.point([0.0; 3]));
            [x - local[0] * z / local[2], y - local[1] * z / local[2], z]
        };
        let slope = view.iter().map(|v| v * v).sum::<f64>() / local[2];
        order_overlapping(stack, base.extent.map(f64::from), projected, slope);
    }
}

// Split at empty space along each axis so a second stack in the same World
// cannot disable correction for the first. No per-frame pair matrix is needed.
fn order_overlapping(
    draws: &mut [RenderDraw],
    [width, height]: [f64; 2],
    projected: impl Fn(&RenderDraw) -> [f64; 3],
    slope: f64,
) {
    draws.sort_unstable_by(|a, b| projected(a)[0].total_cmp(&projected(b)[0]));
    for column in draws.chunk_by_mut(|a, b| projected(b)[0] - projected(a)[0] < width) {
        column.sort_unstable_by(|a, b| projected(a)[1].total_cmp(&projected(b)[1]));
        for stack in column.chunk_by_mut(|a, b| projected(b)[1] - projected(a)[1] < height) {
            if stack.len() < 2 {
                continue;
            }

            // Average the depths at z=0. By affinity this is the ray through
            // the mean projected centre, which preserves the group's mean depth.
            let mut range = (f64::INFINITY, f64::NEG_INFINITY);
            let mut sum = 0.0;
            for draw in stack.iter() {
                let z = projected(draw)[2];
                range = (range.0.min(z), range.1.max(z));
                sum += draw.depth - z * slope;
            }
            if range.0 == range.1 {
                continue;
            }

            let depth = sum / stack.len() as f64;
            for draw in stack {
                draw.depth = depth + projected(draw)[2] * slope;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(
    draws: &mut Vec<RenderDraw>,
    items: &[RenderItem<'_>],
    debug: &[DebugRenderItem],
    surfaces: &[super::super::outputs::scene::SceneOutputSurface],
    plot_planes: &[super::super::outputs::scene::ScenePlotPlane<'_>],
    customs: &BTreeMap<
        super::super::materials::custom_material::CustomMaterialKey,
        PreparedCustomMaterial,
    >,
    lighting: &PreparedLighting,
    view_projection: &[f32; 16],
) {
    draws.clear();
    let mut index = 0;
    while index < items.len() {
        let item = &items[index];
        let custom = customs
            .get(&item.custom_material_key())
            .filter(|_| item.custom_material);
        let sprite = item.particle.filter(|p| p.sprite);
        let transparent = sprite.is_some() || blended(item, custom);
        let material = if transparent {
            RenderMaterialKey::default()
        } else {
            material_key(
                item,
                custom,
                lighting
                    .draws
                    .get(&item.entity)
                    .is_some_and(|d| d.frame.shadow_count > 0),
            )
        };
        let mut end = index + 1;
        let mut z = depth(item, view_projection);
        if !transparent && item.particle.is_some() {
            while end < items.len()
                && items[end].entity == item.entity
                && items[end].particle.is_some()
            {
                z = z.min(depth(&items[end], view_projection));
                end += 1;
            }
        }
        if sprite.is_some_and(|p| p.additive) {
            z = f64::INFINITY;
        }
        // Mesh particles use one group depth, retaining their single instanced draw.
        for i in index..end {
            draws.push(RenderDraw {
                index: RenderDrawIndex::Visual(i),
                key: (item.entity, 0),
                material,
                phase: if transparent {
                    2
                } else {
                    0
                },
                depth: z,
            });
        }
        index = end;
    }
    draws.extend(debug.iter().enumerate().map(|(index, item)| RenderDraw {
        index: RenderDrawIndex::Debug(index),
        key: (item.entity, 1),
        material: RenderMaterialKey::default(),
        phase: 1,
        depth: 0.0,
    }));

    let start = draws.len();
    draws.extend(
        surfaces
            .iter()
            .enumerate()
            .filter(|(_, item)| !item.image_presentation())
            .map(|(index, item)| RenderDraw {
                index: RenderDrawIndex::Surface(index),
                key: (item.entity, 2),
                material: RenderMaterialKey::default(),
                phase: 2,
                depth: f64::from(view_projection[2]) * f64::from(item.model[12])
                    + f64::from(view_projection[6]) * f64::from(item.model[13])
                    + f64::from(view_projection[10]) * f64::from(item.model[14])
                    + f64::from(view_projection[14]),
            }),
    );
    flat_stack_depths(&mut draws[start..], surfaces, view_projection);
    draws.extend(
        plot_planes
            .iter()
            .enumerate()
            .map(|(index, item)| RenderDraw {
                index: RenderDrawIndex::PlotPlane(index),
                key: (item.entity, 3),
                material: RenderMaterialKey::default(),
                phase: 2,
                depth: f64::from(view_projection[2]) * f64::from(item.model[12])
                    + f64::from(view_projection[6]) * f64::from(item.model[13])
                    + f64::from(view_projection[10]) * f64::from(item.model[14])
                    + f64::from(view_projection[14]),
            }),
    );
    draws.sort_unstable_by(RenderDraw::compare);
}

#[cfg(test)]
#[path = "draw_order_tests.rs"]
mod tests;
