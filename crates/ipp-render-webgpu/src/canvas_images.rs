//! Retention and projection of optional Surface images.
use ipp_core::{OutputRef, WorldPublicationId};
use ipp_render_scene::canvas_images::CanvasContent;
use std::collections::BTreeMap;

use crate::device::Target;

pub(super) struct CachedCanvas {
    pub target: Target,
    pub content: Option<CanvasContent>,
    pub damage: Option<ipp_render_scene::canvas_damage::CanvasDamage>,
    pub included: BTreeMap<OutputRef, WorldPublicationId>,
}

/// A child can be attached at multiple distances or to different providers.
/// Never borrow a sibling placement's quality, paint, or refresh deadline.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct CacheKey {
    camera: OutputRef,
    attachment: (u64, u64),
    provider: Option<u64>,
}

impl CacheKey {
    pub fn new(camera: OutputRef, edge: &ipp_core::PublishedWorldAttachment) -> Self {
        Self {
            camera,
            attachment: edge.token.identity(),
            provider: edge.surface_incarnation,
        }
    }
}

#[derive(Default)]
pub(super) struct CacheEntry {
    pub frame: u64,
    pub refresh: ipp_render_scene::surface_cache::SurfaceRefresh,
    pub seen_paint: Option<u64>,
    pub image: Option<CachedCanvas>,
    pub band: Option<u8>,
    pub repaints: u32,
    pub reuses: u32,
    pub painted_at: f64,
}

impl CacheEntry {
    pub fn resident_bytes(&self) -> u32 {
        self.image.as_ref().map_or(0, |image| {
            let target = &image.target;
            target
                .color
                .width()
                .saturating_mul(target.color.height())
                .saturating_mul(if target.owner.is_some() {
                    8
                } else {
                    4
                })
        })
    }

    pub fn record(
        &mut self,
        entity: ipp_core::EntityId,
        mode: ipp_render_scene::statistics::SurfaceCachePresentation,
        time: f64,
    ) -> ipp_render_scene::statistics::SurfaceCacheDiagnostic {
        use ipp_render_scene::statistics::{
            SurfaceCacheDiagnostic, SurfaceCachePresentation as Mode,
        };
        match mode {
            Mode::Repainted => {
                self.repaints = self.repaints.saturating_add(1);
                self.painted_at = time;
            }
            Mode::Reused => self.reuses = self.reuses.saturating_add(1),
            _ => {
                self.image = None;
                if !matches!(mode, Mode::Animated | Mode::Culled) {
                    self.refresh = Default::default();
                }
            }
        }
        let size = self.image.as_ref().map_or([0; 2], |image| {
            [image.target.color.width(), image.target.color.height()]
        });
        SurfaceCacheDiagnostic {
            entity,
            presentation: mode,
            band: self.band.unwrap_or(0),
            size,
            capacity: size,
            repaints: self.repaints,
            reuses: self.reuses,
            painted_at: self.painted_at,
            resident_bytes: self.resident_bytes(),
        }
    }
}
