//! Decide which Canvas presentations can reuse an image. The backend owns
//! the image, its exact publication evidence and the GPU allocation.

use ipp_core::{
    HostRuntime, OutputKind, OutputRef, PublishedWorldAttachment, WorldPublicationId,
    systems::{
        canvas::CanvasPaintEntry,
        surface::{SurfaceCachePolicy, SurfaceGeometry},
    },
};

use crate::{
    assets::{Shader, resource},
    canvas::{CanvasProjection, CanvasScene, projected_size, surface_projection},
};

/// Inputs that can affect the pixels of a retained Canvas.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CanvasContent {
    revisions: [u64; 4],
    extent: [u32; 2],
}

impl CanvasContent {
    /// Capture the publication's revision and logical size together.
    pub fn from_scene(scene: CanvasScene<'_>) -> Self {
        let c = scene.canvas;
        Self {
            revisions: [
                c.layout_revision,
                c.paint_revision,
                c.resource_revision,
                c.paints_revision,
            ],
            extent: c.logical_extent.map(f32::to_bits),
        }
    }

    fn leaf<P: 'static>(host: &HostRuntime, scene: CanvasScene<'_>) -> Option<Self> {
        let canvas = scene.canvas;
        if canvas.interaction.requires_direct()
            || canvas
                .entries
                .iter()
                .any(|e| matches!(e.as_ref(), CanvasPaintEntry::Attachment(_)))
            || canvas.paints.iter().any(|paint| {
                paint
                    .shader
                    .and_then(|key| resource::<Shader<P>>(host, scene.world.id, key.to_u64()))
                    .is_some_and(|shader| shader.source.recipe.features & 64 != 0)
            })
        {
            return None;
        }
        Some(Self::from_scene(scene))
    }
}

/// A Canvas with an authored cache policy or required curved layer grouping.
pub struct SurfaceImage<'a> {
    /// Geometry supplying the surface mapping.
    pub geometry: &'a SurfaceGeometry,
    scene: CanvasScene<'a>,
    model: [f32; 16],
    policy: SurfaceCachePolicy,
    affine: bool,
    layered: bool,
}

impl<'a> SurfaceImage<'a> {
    /// Skip direct presentations before consulting retained allocations.
    pub fn new(
        scene: CanvasScene<'a>,
        edge: &'a PublishedWorldAttachment,
        model: [f32; 16],
    ) -> Option<Self> {
        let geometry = edge.surface_geometry.as_ref()?;
        let affine = geometry.exact_affine(0.).is_some();
        let layered = edge.layer_spacing != 0. && scene.canvas.layers.len() > 1;
        if edge.surface_cache_policy.is_none() && (affine || !layered) {
            return None;
        }
        let policy = edge.surface_cache_policy.unwrap_or(SurfaceCachePolicy {
            direct_distance: 100_000.,
            resolution_scale: 1.,
            allocation_priority: 1.,
            max_refresh_hz: 240.,
            max_texture_size: 0,
            force_cache: false,
        });
        Some(Self {
            geometry,
            scene,
            model,
            policy,
            affine,
            layered,
        })
    }

    /// Apply distance hysteresis, projection and the remaining image budget together.
    pub fn plan<P: 'static>(
        &self,
        host: &HostRuntime,
        view: [f32; 16],
        camera: [f32; 16],
        viewport: [u32; 2],
        previous: Option<u8>,
        used: u64,
    ) -> Option<ImagePlan> {
        let distance = (self.model[12] - camera[12])
            .hypot(self.model[13] - camera[13])
            .hypot(self.model[14] - camera[14]);
        let band = previous.map_or_else(
            || self.policy.initial_band(distance),
            |band| self.policy.band(distance, band),
        );
        let content = CanvasContent::leaf::<P>(host, self.scene);
        if self.affine && (band == 0 || content.is_none() && !self.layered) {
            return None;
        }
        let size = projected_size(
            self.geometry,
            ipp_core::math::multiply(view, self.model),
            viewport,
            self.policy,
        )?;
        let pixels = u64::from(size[0])
            * u64::from(size[1])
            * if self.layered {
                2
            } else {
                1
            };
        (used + pixels <= 16 * 1024 * 1024).then_some(ImagePlan {
            size,
            pixels,
            band,
            content,
            layered: self.layered,
            refresh: self.policy.refresh_interval_at(band),
        })
    }

    /// Rasterize into the image while preserving the original world-space paint basis.
    pub fn projection(&self, view: [f32; 16]) -> CanvasProjection<'a> {
        let extent = self.scene.canvas.logical_extent;
        let physical = self.geometry.physical_extent();
        let scale = std::array::from_fn(|i| physical[i] / f64::from(extent[i]));
        let mut projection = surface_projection(view, self.model, self.geometry, scale, 0.);
        let CanvasProjection::Plane {
            matrix,
            ..
        } = CanvasProjection::viewport(extent)
        else {
            unreachable!()
        };
        match &mut projection {
            CanvasProjection::Plane {
                matrix: target,
                ..
            } => *target = matrix,
            CanvasProjection::Surface {
                image_projection,
                ..
            } => *image_projection = Some(matrix),
            CanvasProjection::Analytic(_) => unreachable!(),
        }
        projection
    }
}

/// Allocation and reuse policy for one frame.
pub struct ImagePlan {
    /// Active image dimensions.
    pub size: [u32; 2],
    /// Count the ownership image on layered surfaces.
    pub pixels: u64,
    /// Distance band to retain.
    pub band: u8,
    /// A reusable leaf, if the content is view independent.
    pub content: Option<CanvasContent>,
    /// Allocate the additional ownership target.
    pub layered: bool,
    refresh: f64,
}

impl ImagePlan {
    /// A throttled image keeps its earlier publication unless the content matches.
    pub fn reusable(&self, previous: Option<CanvasContent>, time: f64, now: f64) -> bool {
        self.content.is_some()
            && (self.content == previous
                || !self.layered && now >= time && now - time < self.refresh)
    }
}

/// An opaque, unclipped Camera covering the entire root can render directly.
pub fn fullscreen_camera(
    host: &HostRuntime,
    scene: CanvasScene<'_>,
) -> Option<(OutputRef, WorldPublicationId, [f64; 2])> {
    let CanvasPaintEntry::Attachment(slot) = scene.canvas.entries.first()?.as_ref() else {
        return None;
    };
    let (output, publication) = scene.child(host, slot)?;
    if output.kind() != OutputKind::Camera || slot.space.is_some() || slot.opacity != 1.0 {
        return None;
    }
    let [w, h] = slot.physical_extent;
    let extent = scene.canvas.logical_extent.map(f64::from);
    let origin = slot.to_drawing([-w * 0.5, h * 0.5]);
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-5 * b.abs().max(1.0);
    if slot.scale[0] <= 0.0
        || !close(slot.scale[0], -slot.scale[1])
        || !close(origin[0], 0.0)
        || !close(origin[1], 0.0)
        || !close(slot.scale[0] * w, extent[0])
        || !close(-slot.scale[1] * h, extent[1])
        || slot.clip[0] > 0.0
        || slot.clip[1] > 0.0
        || f64::from(slot.clip[2]) < extent[0]
        || f64::from(slot.clip[3]) < extent[1]
    {
        return None;
    }
    Some((output, publication, slot.physical_extent))
}

#[test]
fn only_single_layer_leaves_can_reuse_changed_content_during_throttling() {
    let current = CanvasContent {
        revisions: [1; 4],
        extent: [64f32.to_bits(); 2],
    };
    let previous = CanvasContent {
        revisions: [1, 0, 1, 1],
        ..current
    };
    let mut plan = ImagePlan {
        size: [64, 64],
        pixels: 4096,
        band: 1,
        content: Some(current),
        layered: false,
        refresh: 0.25,
    };

    assert!(plan.reusable(Some(current), 1., 2.));
    assert!(plan.reusable(Some(previous), 1., 1.125));
    assert!(!plan.reusable(Some(previous), 1., 1.25));
    assert!(!plan.reusable(Some(previous), 1., 0.9));

    plan.layered = true;
    assert!(!plan.reusable(Some(previous), 1., 1.125));
    assert!(plan.reusable(Some(current), 1., 1.125));

    plan.content = None;
    assert!(!plan.reusable(None, 1., 1.125));
}
