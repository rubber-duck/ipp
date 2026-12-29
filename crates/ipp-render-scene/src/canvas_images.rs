//! Decide which Canvas presentations can reuse an image. The backend owns
//! the image, its exact publication evidence and the GPU allocation.

use ipp_core::{
    HostRuntime, OutputKind, OutputRef, WorldPublicationId,
    systems::{canvas::CanvasPaintEntry, surface::SurfaceGeometry},
};

use crate::{
    assets::{Shader, resource},
    canvas::{CanvasProjection, CanvasScene, surface_projection},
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

    /// Only changes to paint can be deferred by an image refresh limit.
    pub fn same_resources(&self, next: &Self) -> bool {
        self.revisions[0] == next.revisions[0]
            && self.revisions[2..] == next.revisions[2..]
            && self.extent == next.extent
    }

    /// The budget pass has already checked interaction at this placement.
    pub fn leaf<P: 'static>(host: &HostRuntime, scene: CanvasScene<'_>) -> Option<Self> {
        let canvas = scene.canvas;
        if canvas.entries.iter().any(|e| crate::canvas::live_paint(e))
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

/// Rasterize into a retained image with the original world-space paint basis.
pub fn image_projection(
    geometry: &SurfaceGeometry,
    extent: [f32; 2],
    view: [f32; 16],
    model: [f32; 16],
) -> CanvasProjection<'_> {
    let physical = geometry.physical_extent();
    let scale = std::array::from_fn(|i| physical[i] / f64::from(extent[i]));
    let mut projection = surface_projection(view, model, geometry, scale, 0.);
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
fn only_paint_changes_can_be_deferred() {
    let current = CanvasContent {
        revisions: [1; 4],
        extent: [64f32.to_bits(); 2],
    };
    let previous = CanvasContent {
        revisions: [1, 0, 1, 1],
        ..current
    };
    assert!(current.same_resources(&previous));
    for field in [0, 2, 3] {
        let mut changed = previous;
        changed.revisions[field] += 1;
        assert!(!current.same_resources(&changed));
    }
    assert!(!current.same_resources(&CanvasContent {
        extent: [32f32.to_bits(); 2],
        ..previous
    }));
}
