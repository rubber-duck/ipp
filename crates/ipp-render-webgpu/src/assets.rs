use ipp_core::services::asset_management::AssetLoader;
use ipp_render_scene::{assets, mesh::MeshVertex};
use std::rc::Rc;
use wgpu::util::DeviceExt;

use crate::device::Graphics;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MeshLayout {
    Full,
    Plot,
    PaintedPlot,
}

#[derive(Clone)]
pub(super) struct MeshBuffers {
    pub layout: MeshLayout,
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub count: u32,
}

pub(super) type WebGpuMesh = assets::Mesh<MeshBuffers>;
pub(super) type TextureViews = (wgpu::BindGroup, wgpu::BindGroup, wgpu::TextureView);
pub(super) type WebGpuTexture = assets::Texture<TextureViews>;

pub(super) fn mesh_loader(device: Rc<Graphics>) -> impl AssetLoader<Data = WebGpuMesh> {
    assets::mesh_loader(async move |vertices, indices| {
        device
            .upload(|| MeshBuffers::upload(&device, vertices, indices))
            .await
    })
}

pub(super) fn texture_loader(device: Rc<Graphics>) -> impl AssetLoader<Data = WebGpuTexture> {
    assets::texture_loader(async move |asset| {
        device
            .upload(|| device.texture(asset.width(), asset.height(), asset.pixels()))
            .await
    })
}

impl MeshBuffers {
    pub fn upload(device: &Graphics, vertices: &[MeshVertex], indices: &[u16]) -> Option<Self> {
        Self::upload_vertices(device, vertices, indices, MeshLayout::Full)
    }

    pub fn upload_indices(device: &Graphics, indices: &[u16]) -> wgpu::Buffer {
        device
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("IPP mesh indices"),
                contents: bytemuck::cast_slice(indices),
                usage: wgpu::BufferUsages::INDEX,
            })
    }

    pub fn upload_vertices<T: bytemuck::Pod>(
        device: &Graphics,
        vertices: &[T],
        indices: &[u16],
        layout: MeshLayout,
    ) -> Option<Self> {
        if vertices.is_empty() || indices.is_empty() {
            return None;
        }
        let buffers = MeshBuffers {
            layout,
            vertices: device
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("IPP mesh vertices"),
                    contents: bytemuck::cast_slice(vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                }),
            indices: Self::upload_indices(device, indices),
            count: indices.len() as u32,
        };
        device
            .uploads
            .add(std::mem::size_of_val(vertices) + std::mem::size_of_val(indices));
        Some(buffers)
    }
}
