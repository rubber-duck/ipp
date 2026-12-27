use crate::{
    assets::{MeshBuffers, MeshLayout},
    device::Graphics as Device,
};
use ipp_core::systems::plot::{PlotMesh, PlotMeshVariant};
use ipp_render_scene::mesh::{MeshUpload, MeshVertex, PlotLayout};

pub(super) struct DerivedMesh {
    pub(super) buffers: MeshBuffers,
}

pub(super) type DerivedMeshes = ipp_render_scene::mesh::DerivedMeshes<DerivedMesh>;

impl MeshUpload for DerivedMesh {
    type Device = Device;

    fn debug(device: &Device, vertices: &[MeshVertex], indices: &[u16]) -> Option<Self> {
        Some(Self {
            buffers: MeshBuffers::upload(device, vertices, indices)?,
        })
    }

    fn plot(device: &Device, mesh: &PlotMesh, indices: &[u16], layout: PlotLayout) -> Option<Self> {
        #[cfg(feature = "instrumentation")]
        let _trace = ipp_core::profiling::CpuTraceScope::new("RenderService.mesh-upload");
        let color = |i, colors: &[[f32; 3]]| colors.get(i).copied().unwrap_or([1.; 3]);
        let buffers = if layout.custom {
            let material = mesh
                .material
                .as_ref()
                .filter(|_| layout.variant == PlotMeshVariant::Data);
            let vertices = mesh
                .positions
                .iter()
                .enumerate()
                .map(|(i, &[x, y, z])| {
                    let [r, g, b] = color(i, material.map_or(&mesh.colors, |m| &m.colors));
                    let [u, v] = material
                        .and_then(|m| m.uvs.get(i))
                        .copied()
                        .unwrap_or([0.; 2]);
                    let [nx, ny, nz] = material
                        .and_then(|m| m.normals.get(i))
                        .copied()
                        .unwrap_or([0.; 3]);
                    [x, y, z, r, g, b, u, v, nx, ny, nz]
                })
                .collect::<Vec<_>>();
            MeshBuffers::upload_vertices(device, &vertices, indices, MeshLayout::PaintedPlot)?
        } else {
            let vertices = mesh
                .positions
                .iter()
                .enumerate()
                .map(|(i, &[x, y, z])| {
                    let [r, g, b] = color(i, &mesh.colors);
                    [x, y, z, r, g, b]
                })
                .collect::<Vec<_>>();
            MeshBuffers::upload_vertices(device, &vertices, indices, MeshLayout::Plot)?
        };

        Some(DerivedMesh {
            buffers,
        })
    }

    fn reordered(&self, device: &Device, indices: &[u16]) -> Option<Self> {
        Some(Self {
            buffers: MeshBuffers {
                layout: self.buffers.layout,
                vertices: self.buffers.vertices.clone(),
                indices: MeshBuffers::upload_indices(device, indices),
                count: self.buffers.count,
            },
        })
    }
}
