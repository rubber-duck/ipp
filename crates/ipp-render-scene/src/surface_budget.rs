//! Plan visible Canvas images for a camera without changing dependency or
//! painter order. Only references to the requests participate in ranking.

use crate::{
    canvas::{CanvasScene, projected_footprint, surface_layer_depth},
    surface_cache::SurfaceRefresh,
};
use ipp_core::{
    EntityId, HostRuntime, OutputKind, PublishedWorldAttachment, WorldId,
    systems::surface::SurfaceCachePolicy,
};

/// Shared working limit, in four-byte texels, across nested Camera targets
/// and cached Canvas images. A layered image also needs an ownership plane.
pub const TARGET_PIXELS: u64 = 16 * 1024 * 1024;

/// Required images without an authored cache always show current content.
pub fn image_policy(edge: &PublishedWorldAttachment) -> SurfaceCachePolicy {
    edge.surface_cache_policy.unwrap_or(SurfaceCachePolicy {
        direct_distance: 100_000.,
        resolution_scale: 1.,
        allocation_priority: 1.,
        max_refresh_hz: 240.,
        max_texture_size: 0,
        force_cache: false,
    })
}

/// Camera distance to the Surface anchor, in World metres.
pub fn anchor_distance(model: [f32; 16], camera: [f32; 16]) -> f32 {
    (model[12] - camera[12])
        .hypot(model[13] - camera[13])
        .hypot(model[14] - camera[14])
}

/// Camera inputs for the allocation pass.
pub struct SurfaceBudgetView {
    /// Camera view-projection matrix.
    pub projection: [f32; 16],
    /// Camera pose in the same scene.
    pub camera: [f32; 16],
    /// Physical render target extent.
    pub viewport: [u32; 2],
}

/// Per-attachment policy snapshot. Previewing a request must never advance
/// hysteresis or animation state a second time.
#[derive(Clone, Copy, Default)]
pub struct SurfaceHistory {
    /// Previous distance band for this exact placement.
    pub band: Option<u8>,
    /// Last observed paint publication.
    pub paint: Option<u64>,
    /// Animation classifier for the attachment.
    pub refresh: SurfaceRefresh,
}

/// Raster demand and the resulting admission choice. The renderer keeps this
/// with its original visit so image preparation never reorders the scene.
pub struct SurfaceRequest<C> {
    /// Active image dimensions.
    pub size: [u32; 2],
    /// Four-byte texels including any layer ownership plane.
    pub pixels: u64,
    /// Content key for leaf images, absent for images requiring current paint.
    pub content: Option<C>,
    /// Whether this image fits the shared target limit and optional byte budget.
    pub admitted: bool,
    required: bool,
    score: f64,
    key: (WorldId, EntityId),
}

impl<C> SurfaceRequest<C> {
    fn new(
        key: (WorldId, EntityId),
        size: [u32; 2],
        coverage: f64,
        policy: SurfaceCachePolicy,
        layered: bool,
        required: bool,
        content: Option<C>,
    ) -> Self {
        let pixels = u64::from(size[0])
            * u64::from(size[1])
            * if layered {
                2
            } else {
                1
            };
        Self {
            size,
            pixels,
            content,
            admitted: true,
            required,
            score: coverage * f64::from(policy.allocation_priority),
            key,
        }
    }
}

impl SurfaceBudgetView {
    /// Skip direct-only placements before they can compete for storage.
    pub fn request<C>(
        &self,
        host: &HostRuntime,
        edge: &PublishedWorldAttachment,
        model: [f32; 16],
        interaction_eligible: bool,
        mut history: SurfaceHistory,
        leaf: impl FnOnce(&HostRuntime, CanvasScene<'_>) -> Option<C>,
    ) -> Option<SurfaceRequest<C>> {
        let output = edge.output?;
        if output.kind() != OutputKind::Canvas {
            return None;
        }
        let geometry = edge.surface_geometry.as_ref()?;
        let affine = geometry.exact_affine(0.).is_some();
        let depth = surface_layer_depth(host, edge);
        let layered = depth != 0.;
        let policy = image_policy(edge);
        if affine {
            if edge.surface_cache_policy.is_none() || layered {
                return None;
            }
            let distance = anchor_distance(model, self.camera);
            let band = history.band.map_or_else(
                || policy.initial_band(distance),
                |band| policy.band(distance, band),
            );
            if band == 0 {
                return None;
            }
        } else if !layered && edge.surface_cache_policy.is_none() {
            return None;
        }

        let scene = CanvasScene::new(host, output, host.attached_publication(edge)?.id)?;
        let interaction = interaction_eligible && scene.canvas.interaction.requires_direct();
        let changed = history.paint != Some(scene.canvas.paint_revision);
        if affine
            && (interaction
                || history
                    .refresh
                    .direct_while_animated(policy.force_cache, changed))
        {
            return None;
        }
        let content = (!interaction).then(|| leaf(host, scene)).flatten();
        if affine && content.is_none() {
            return None;
        }

        let (size, coverage) = projected_footprint(
            &**geometry,
            depth,
            ipp_core::math::multiply(self.projection, model),
            self.viewport,
            policy,
        )?;
        Some(SurfaceRequest::new(
            (edge.token.parent().id(), edge.anchor),
            size,
            coverage,
            policy,
            layered,
            !affine,
            content,
        ))
    }
}

/// Reserve the required projected images first. When demand exceeds the
/// remaining storage, use clipped viewport coverage times authored priority.
/// A larger image that does not fit cannot block smaller feasible requests.
pub fn admit<V, C>(
    visits: &mut [V],
    request_for: impl Fn(&mut V) -> Option<&mut SurfaceRequest<C>>,
    used_pixels: u64,
    optional_bytes: usize,
) {
    let mut available = TARGET_PIXELS.saturating_sub(used_pixels);
    let mut optional = (optional_bytes / 4) as u64;
    let mut demand = 0u64;
    let mut optional_demand = 0u64;
    for request in visits.iter_mut().filter_map(&request_for) {
        request.admitted = true;
        demand = demand.saturating_add(request.pixels);
        if !request.required {
            optional_demand = optional_demand.saturating_add(request.pixels);
        }
    }
    if demand <= available && optional_demand <= optional {
        return;
    }

    // Most camera views fit: no sorting or allocation on that path.
    let mut order: Vec<_> = visits.iter_mut().filter_map(request_for).collect();
    order.sort_unstable_by(|a, b| {
        b.required
            .cmp(&a.required)
            .then_with(|| b.score.total_cmp(&a.score))
            .then_with(|| a.key.cmp(&b.key))
    });
    for request in order {
        if request.pixels > available || (!request.required && request.pixels > optional) {
            request.admitted = false;
            continue;
        }
        available -= request.pixels;
        if !request.required {
            optional -= request.pixels;
        }
    }
}

#[cfg(test)]
#[path = "surface_budget_tests.rs"]
mod tests;
