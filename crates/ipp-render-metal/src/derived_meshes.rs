use crate::device::{Device, MeshBuffers};
use ipp_core::systems::plot::{PlotMesh, PlotMeshVariant};
use ipp_render_scene::mesh::{MeshUpload, MeshVertex, PlotLayout};

pub(super) struct DerivedMesh {
    pub(super) buffers: MeshBuffers,
    pub(super) triangles: u32,
    pub(super) vertex_mode: f32,
}

pub(super) type DerivedMeshes = ipp_render_scene::mesh::DerivedMeshes<DerivedMesh>;

impl MeshUpload for DerivedMesh {
    type Device = Device;

    fn debug(device: &Device, vertices: &[MeshVertex], indices: &[u16]) -> Option<Self> {
        Some(Self {
            buffers: device.mesh(vertices, indices)?,
            triangles: (indices.len() / 3) as u32,
            vertex_mode: 0.0,
        })
    }

    fn plot(device: &Device, mesh: &PlotMesh, indices: &[u16], layout: PlotLayout) -> Option<Self> {
        #[cfg(feature = "instrumentation")]
        let _trace = ipp_core::profiling::CpuTraceScope::new("RenderService.mesh-upload");
        // A blended variant always addresses the original vertex stream.
        // Opaque draws may pack just their subset as a flat triangle list.
        let optical = layout.custom && layout.variant == PlotMeshVariant::Data;
        let buffers = if optical {
            let material = mesh.material.as_ref()?;
            let vertex = |i: usize| {
                let [x, y, z] = mesh.positions[i];
                let [r, g, b] = material.colors.get(i).copied().unwrap_or([1.0; 3]);
                let [nx, ny, nz] = material.normals.get(i).copied().unwrap_or([0.0; 3]);
                let [u, v] = material.uvs.get(i).copied().unwrap_or([0.0; 2]);
                [x, y, z, r, g, b, u, v, nx, ny, nz]
            };
            if layout.blended {
                let vertices: Vec<_> = (0..mesh.positions.len()).map(vertex).collect();
                device.mesh(&vertices, indices)?
            } else {
                let vertices: Vec<_> = indices.iter().map(|&i| vertex(usize::from(i))).collect();
                device.plot_triangles(&vertices)?
            }
        } else {
            let vertex = |i: usize| {
                let [x, y, z] = mesh.positions[i];
                let [r, g, b] = mesh.colors.get(i).copied().unwrap_or([1.0; 3]);
                [x, y, z, r, g, b]
            };
            if layout.blended
                || mesh.positions.len() * size_of::<[f32; 6]>() + size_of_val(indices)
                    < indices.len() * size_of::<[f32; 6]>()
            {
                let vertices: Vec<_> = (0..mesh.positions.len()).map(vertex).collect();
                device.mesh(&vertices, indices)?
            } else {
                let vertices: Vec<_> = indices.iter().map(|&i| vertex(usize::from(i))).collect();
                device.plot_triangles(&vertices)?
            }
        };

        Some(DerivedMesh {
            buffers,
            triangles: (indices.len() / 3) as u32,
            vertex_mode: if optical {
                -2.0
            } else {
                -1.0
            },
        })
    }

    fn reordered(&self, device: &Device, indices: &[u16]) -> Option<Self> {
        Some(Self {
            buffers: device.reordered_mesh(&self.buffers, indices)?,
            triangles: self.triangles,
            vertex_mode: self.vertex_mode,
        })
    }
}
