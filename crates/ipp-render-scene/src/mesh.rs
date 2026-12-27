//! Mesh input packing from decoded assets.

use crate::triangle_order::{TriangleOrder, TriangleSorter};
use ipp_core::{
    MeshAsset,
    services::asset_management::builtin,
    systems::{
        geometry::GeometryPrimitiveVisual,
        plot::{PlotMesh, PlotMeshVariant, PlotPreparedGeometry, PlotPublishedMesh},
    },
};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    sync::{Arc, Weak},
};

/// Interleaved mesh input for vertex fetch or device-buffer indexing.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct MeshVertex {
    /// Homogeneous position.
    pub position: [f32; 4],
    /// Linear RGB and texture weight.
    pub color_weight: [f32; 4],
    /// Texture coordinates.
    pub uv: [f32; 4],
    /// Skin palette indices.
    pub joints: [u32; 4],
    /// Skinning weights.
    pub joint_weights: [f32; 4],
    /// Object-space normal.
    pub normal: [f32; 4],
}

/// Pack the available streams with the standard default values.
pub fn mesh_vertices(mesh: &MeshAsset) -> Result<Vec<MeshVertex>, String> {
    let mut vertices = Vec::new();
    vertices
        .try_reserve_exact(mesh.vertex_count())
        .map_err(|error| error.to_string())?;
    for (i, &[x, y, z]) in mesh.positions().iter().enumerate() {
        let [r, g, b] = mesh.colors().map_or([1.0; 3], |colors| colors[i]);
        let weight = mesh
            .texture_weights()
            .map_or(1.0, |weights| f32::from(weights[i]) / 255.0);
        let [u, v] = mesh.uvs().map_or([0.0; 2], |uvs| uvs[i]);
        let [nx, ny, nz] = mesh.normals().map_or([0.0; 3], |normals| normals[i]);
        vertices.push(MeshVertex {
            position: [x, y, z, 1.0],
            color_weight: [r, g, b, weight],
            uv: [u, v, 0.0, 0.0],
            joints: mesh
                .joint_indices()
                .map_or([0; 4], |joints| joints[i].map(u32::from)),
            joint_weights: mesh
                .joint_weights()
                .map_or([1.0, 0.0, 0.0, 0.0], |weights| weights[i]),
            normal: [nx, ny, nz, 0.0],
        });
    }
    Ok(vertices)
}

/// Original topology for one generated draw, including custom material fallback.
pub fn plot_indices(mesh: &PlotMesh, variant: PlotMeshVariant) -> Option<&[u16]> {
    Some(match variant {
        PlotMeshVariant::Default => &mesh.indices,
        PlotMeshVariant::Data => &mesh.material.as_ref()?.data_indices,
        PlotMeshVariant::Decoration => &mesh.material.as_ref()?.decoration_indices,
    })
}

/// Stream and topology requirements for a retained Plot upload.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct PlotLayout {
    /// Select the appropriate subset of triangles.
    pub variant: PlotMeshVariant,
    /// Use the resolved material's vertex streams.
    pub custom: bool,
    /// Keep mesh-local vertex indices for camera ordering.
    pub blended: bool,
}

/// Device-specific upload of shared debug and plot geometry.
pub trait MeshUpload: Sized {
    /// Device that owns the buffers.
    type Device;

    /// Upload an indexed built-in shape.
    fn debug(device: &Self::Device, vertices: &[MeshVertex], indices: &[u16]) -> Option<Self>;

    /// Upload a selected chart mesh, retaining its original triangle order.
    fn plot(
        device: &Self::Device,
        mesh: &PlotMesh,
        indices: &[u16],
        layout: PlotLayout,
    ) -> Option<Self>;

    /// Bind fresh immutable indices to the same vertices. Previously encoded
    /// views may still be in flight, so never overwrite their buffers.
    fn reordered(&self, device: &Self::Device, indices: &[u16]) -> Option<Self>;
}

type PlotKey = (usize, usize, PlotLayout);

struct PlotUpload<M> {
    source: Weak<PlotPreparedGeometry>,
    original: M,
    views: Vec<PlotView<M>>,
}

struct PlotView<M> {
    used: bool,
    order: TriangleOrder,
    reordered: Option<M>,
}

/// Retain successful uploads across cameras. A failed upload leaves the entry vacant.
pub struct DerivedMeshes<M> {
    debug: BTreeMap<[u32; 6], (u64, M)>,
    plots: BTreeMap<PlotKey, PlotUpload<M>>,
    sorter: TriangleSorter,
}

impl<M> Default for DerivedMeshes<M> {
    fn default() -> Self {
        Self {
            debug: BTreeMap::new(),
            plots: BTreeMap::new(),
            sorter: TriangleSorter::default(),
        }
    }
}

impl<M: MeshUpload> DerivedMeshes<M> {
    /// Once per composed frame, expire unused orders and released geometry.
    pub fn retain(&mut self, frame: u64) {
        self.debug.retain(|_, (last, _)| frame - *last <= 2);
        if self.plots.is_empty() {
            return;
        }

        self.plots.retain(|_, upload| {
            upload
                .views
                .retain_mut(|view| std::mem::take(&mut view.used));
            upload.source.strong_count() > 0
        });
        if self.plots.is_empty() {
            self.sorter = TriangleSorter::default();
        }
    }

    /// Resolve a visual by its shape parameters, ignoring color and pose.
    pub fn debug(
        &mut self,
        device: &M::Device,
        visual: &GeometryPrimitiveVisual,
        frame: u64,
    ) -> Option<&M> {
        let (last, mesh) = match self.debug.entry(visual.mesh_key()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let mesh = builtin::debug_mesh(visual).ok()?;
                let vertices = mesh_vertices(&mesh).ok()?;
                let uploaded = M::debug(device, &vertices, mesh.indices())?;
                entry.insert((frame, uploaded))
            }
        };
        *last = frame;
        Some(mesh)
    }

    /// Resolve one draw. Blended draws supply the full local-to-clip matrix,
    /// including the spatial attachment chain and the Camera projection.
    pub fn plot(
        &mut self,
        device: &M::Device,
        plot: &PlotPublishedMesh,
        custom: bool,
        projection: Option<[f32; 16]>,
    ) -> Option<&M> {
        self.plot_mesh(
            device,
            &plot.geometry,
            plot.mesh_index,
            plot.variant,
            custom,
            projection,
        )
    }

    fn plot_mesh(
        &mut self,
        device: &M::Device,
        geometry: &Arc<PlotPreparedGeometry>,
        index: usize,
        variant: PlotMeshVariant,
        custom: bool,
        projection: Option<[f32; 16]>,
    ) -> Option<&M> {
        let layout = PlotLayout {
            variant,
            custom,
            blended: projection.is_some(),
        };

        // The weak reference holds this allocation identity until eviction.
        let key = (Arc::as_ptr(geometry) as usize, index, layout);
        let mesh = geometry.meshes.get(index)?;
        let indices = plot_indices(mesh, variant)?;
        let entry = match self.plots.entry(key) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let original = M::plot(device, mesh, indices, layout)?;
                entry.insert(PlotUpload {
                    source: Arc::downgrade(geometry),
                    original,
                    views: Vec::new(),
                })
            }
        };
        if projection.is_none() || indices.len() <= 3 {
            return Some(&entry.original);
        }

        // Equal local-to-clip transforms can share an order across cameras or
        // instances. Recycle a previous frame's slot only before its first draw.
        let slot = entry
            .views
            .iter()
            .position(|v| v.order.projection == projection)
            .or_else(|| entry.views.iter().position(|v| !v.used))
            .unwrap_or_else(|| {
                entry.views.push(PlotView {
                    used: false,
                    order: TriangleOrder::default(),
                    reordered: None,
                });
                entry.views.len() - 1
            });
        let view = &mut entry.views[slot];
        view.used = true;

        if self
            .sorter
            .update(&mut view.order, &mesh.positions, indices, projection)
        {
            if view.order.indices() == indices {
                view.reordered = None;
            } else {
                let Some(upload) = entry.original.reordered(device, view.order.indices()) else {
                    // A failed upload must retry even when the projection is unchanged.
                    entry.views.swap_remove(slot);
                    return None;
                };
                view.reordered = Some(upload);
            }
        }

        Some(
            entry.views[slot]
                .reordered
                .as_ref()
                .unwrap_or(&entry.original),
        )
    }
}

#[cfg(test)]
#[path = "mesh_tests.rs"]
mod tests;
