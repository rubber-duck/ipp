//! Renderer-owned images for Canvas paint and authored Surface caching.

use ipp_render_scene::{screen_damage::CanvasSurfaceView, surface_cache::SurfaceRefresh};
use std::{rc::Rc, sync::Arc};

use crate::{canvas::CanvasScene, canvas_damage::CanvasDamage, device::Target};
use ipp_core::{WorldPublicationId, systems::canvas::CanvasPaintEntry};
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
    pub(super) history: crate::composition::statistics::ImageHistory,
    pub(super) target: Rc<Target>,
    pub(super) bounds: [f32; 4],
}

impl ProjectedPaint {
    pub(super) fn content(
        scene: CanvasScene<'_>,
        entries: &[Arc<CanvasPaintEntry>],
    ) -> Option<CanvasContent> {
        if entries.len() < 2
            || scene.canvas.interaction.requires_direct()
            || entries
                .iter()
                .any(|entry| ipp_render_scene::canvas::live_paint(entry))
        {
            return None;
        }

        // The root viewport has no world-space lighting. On a Surface the key
        // also contains the exact presentation transform and lighting used by authored paints.
        Some(CanvasContent::from_scene(scene))
    }
}

/// Per-attachment policy state survives transient evictions while the attachment
/// is live. A replacement attachment starts with new history and no image.
pub(super) struct SurfaceActivity {
    pub(super) output: ipp_core::OutputRef,
    pub(super) token: ipp_core::WorldAttachmentToken,
    pub(super) history: crate::composition::statistics::ImageHistory,
    pub(super) cached: Option<CachedCanvas>,
    pub(super) band: u8,
    pub(super) frame: u64,
    pub(super) seen_paint: u64,
    pub(super) refresh: SurfaceRefresh,
}

pub(super) struct CachedCanvas {
    pub(super) target: Rc<Target>,
    pub(super) content: Option<CanvasContent>,
    pub(super) damage: Option<CanvasDamage>,
    pub(super) publication: WorldPublicationId,
    pub(super) frame: u64,
    pub(super) time: f64,
}
