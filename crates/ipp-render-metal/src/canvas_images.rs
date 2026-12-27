//! Renderer-owned images for Canvas paint and authored Surface caching.

use ipp_render_scene::screen_damage::CanvasSurfaceView;
use std::{rc::Rc, sync::Arc};

use crate::{canvas::CanvasScene, canvas_damage::CanvasDamage, device::Target};
use ipp_core::{
    WorldPublicationId,
    systems::canvas::{CanvasPaintEntry, CanvasPrimitive},
};
use ipp_render_scene::canvas_images::CanvasContent;

/// Screen-space paint is reusable only for the same view, Canvas and target extent.
pub(super) struct ProjectedPaint {
    pub(super) content: CanvasContent,
    pub(super) view: Option<CanvasSurfaceView>,
    pub(super) size: [u32; 2],
    pub(super) frame: u64,
    pub(super) image: Option<PaintImage>,
}

#[derive(Clone)]
pub(super) struct PaintImage {
    pub(super) target: Rc<Target>,
    pub(super) bounds: [f32; 4],
}

impl ProjectedPaint {
    pub(super) fn content(
        scene: CanvasScene<'_>,
        entries: &[Arc<CanvasPaintEntry>],
    ) -> Option<CanvasContent> {
        let live = |entry: &Arc<CanvasPaintEntry>| match entry.as_ref() {
            CanvasPaintEntry::Primitive {
                primitive,
                ..
            } => matches!(primitive, CanvasPrimitive::Html { .. }),
            CanvasPaintEntry::Attachment(_) => true,
        };
        if entries.len() < 2
            || scene.canvas.interaction.requires_direct()
            || entries.iter().any(live)
        {
            return None;
        }

        // The root viewport has no world-space lighting. On a Surface the key
        // also contains the exact presentation transform and lighting used by authored paints.
        Some(CanvasContent::from_scene(scene))
    }
}

pub(super) struct CachedCanvas {
    pub(super) target: Rc<Target>,
    pub(super) content: Option<CanvasContent>,
    pub(super) damage: Option<CanvasDamage>,
    pub(super) publication: WorldPublicationId,
    pub(super) frame: u64,
    pub(super) time: f64,
    pub(super) band: u8,
}
