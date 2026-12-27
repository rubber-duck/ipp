//! Reusable CPU preparation storage shared by sequential World submissions.
//! Entries are frame-local indices; no World references or GPU borrows survive a call.

use super::super::outputs::scene::{
    RenderEntity, SceneDebug as DebugRenderItem, SceneItem as RenderItem,
};

#[derive(Clone, Copy)]
pub(in crate::services::render) enum RenderDrawIndex {
    Visual(usize),
    Debug(usize),
    Surface(usize),
    SurfacePatch(usize, Option<u32>, usize, usize),
    PlotPlane(usize),
}

pub(in crate::services::render) enum RenderDrawItem<'a> {
    BeginPlanarReflections,
    ResolveReflections,
    Visual(&'a RenderItem<'a>),
    Debug(&'a DebugRenderItem),
    Surface(&'a super::super::outputs::scene::SceneOutputSurface),
    SurfacePatch(
        &'a super::super::outputs::scene::SceneOutputSurface,
        Option<u32>,
        usize,
    ),
    PlotPlane(&'a super::super::outputs::scene::ScenePlotPlane<'a>),
}

impl RenderDrawIndex {
    pub fn resolve<'a>(
        self,
        items: &'a [RenderItem<'a>],
        debug: &'a [DebugRenderItem],
        surfaces: &'a [super::super::outputs::scene::SceneOutputSurface],
        plot_planes: &'a [super::super::outputs::scene::ScenePlotPlane<'a>],
    ) -> RenderDrawItem<'a> {
        match self {
            Self::Visual(index) => RenderDrawItem::Visual(&items[index]),
            Self::Debug(index) => RenderDrawItem::Debug(&debug[index]),
            Self::Surface(index) => RenderDrawItem::Surface(&surfaces[index]),
            Self::SurfacePatch(index, group, _, patch) => {
                RenderDrawItem::SurfacePatch(&surfaces[index], group, patch)
            }
            Self::PlotPlane(index) => RenderDrawItem::PlotPlane(&plot_planes[index]),
        }
    }

    pub fn order(self) -> (usize, usize) {
        match self {
            Self::Visual(index) | Self::Debug(index) => (index, 0),
            Self::Surface(index) | Self::PlotPlane(index) => (index, 0),
            Self::SurfacePatch(_, _, painter_order, patch) => (painter_order, patch),
        }
    }
}

pub(in crate::services::render) struct RenderDraw {
    pub index: RenderDrawIndex,
    pub key: (RenderEntity, u8),
    pub depth: f64,
    pub material: super::draw_order::RenderMaterialKey,
    pub phase: u8,
}

impl RenderDraw {
    pub fn compare(&self, other: &Self) -> std::cmp::Ordering {
        self.phase
            .cmp(&other.phase)
            .then_with(|| match self.phase {
                0 => self
                    .material
                    .cmp(&other.material)
                    .then_with(|| self.depth.total_cmp(&other.depth)),
                2 => other.depth.total_cmp(&self.depth),
                _ => std::cmp::Ordering::Equal,
            })
            .then_with(|| self.key.cmp(&other.key))
            .then_with(|| self.index.order().cmp(&other.index.order()))
    }
}

pub(in crate::services::render) struct RenderShadowCaster {
    pub item: usize,
    pub config: super::super::materials::shader::RenderShaderConfig,
}

#[derive(Default)]
pub(in crate::services::render) struct RenderFrameScratch {
    pub draws: Vec<RenderDraw>,
    pub casters: Vec<RenderShadowCaster>,
    pub shadow_frusta: Vec<[ipp_core::systems::geometry::GeometryPlane; 6]>,
    pub shadow_visibility: Vec<bool>,
    pub shadow_queries: Vec<usize>,
    pub instances: Vec<[f32; 20]>,
    pub patches: Vec<usize>,
    pub patch_ranges: Vec<[u32; 2]>,
    pub surface_instances: Vec<super::super::device::SurfacePathInstance>,
}

impl RenderFrameScratch {
    pub fn clear(&mut self) {
        self.draws.clear();
        self.casters.clear();
        self.shadow_frusta.clear();
        self.shadow_visibility.clear();
        self.instances.clear();
        self.surface_instances.clear();
        self.patches.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::render::device::{SurfacePathDescriptor, SurfacePathInstance};

    #[test]
    fn projected_patch_ties_follow_logical_order_instead_of_plane_ids() {
        // Plane IDs change with physical position; a patch's paint priority
        // remains the destination entry order. Patch order is a separate tie.
        let upper_id = RenderDrawIndex::SurfacePatch(0, Some(8), 1, 300);
        let lower_id = RenderDrawIndex::SurfacePatch(0, Some(0), 2, 0);
        assert!(upper_id.order() < lower_id.order());
        assert!(RenderDrawIndex::SurfacePatch(0, Some(8), 1, 299).order() < upper_id.order());
    }

    #[test]
    fn clear_preserves_surface_buffer_capacity() {
        let mut scratch = RenderFrameScratch::default();
        let instance = SurfacePathInstance {
            bounds: [0.0; 4],
            placement: [0.0; 4],
            color: [1.0; 4],
            descriptor: SurfacePathDescriptor::new([0, 1], 0),
        };
        scratch.surface_instances.extend([instance; 256]);
        let instance_capacity = scratch.surface_instances.capacity();
        let pointer = scratch.surface_instances.as_ptr();

        scratch.clear();
        scratch.surface_instances.extend([instance; 200]);

        assert_eq!(scratch.surface_instances.capacity(), instance_capacity);
        assert_eq!(scratch.surface_instances.as_ptr(), pointer);
    }
}
