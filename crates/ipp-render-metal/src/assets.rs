use ipp_core::services::asset_management::AssetLoader;
use ipp_render_scene::assets;
pub(super) use ipp_render_scene::assets::resource as asset;
use std::rc::Rc;

use crate::device::{Device, MeshBuffers, Object};

pub(super) type MetalMesh = assets::Mesh<MeshBuffers>;
pub(super) type MetalTexture = assets::Texture<Object>;

pub(super) fn mesh_loader(device: Rc<Device>) -> impl AssetLoader<Data = MetalMesh> {
    assets::mesh_loader(async move |vertices, indices| {
        device
            .mesh(vertices, indices)
            .ok_or_else(|| "Metal mesh allocation failed".into())
    })
}

pub(super) fn texture_loader(device: Rc<Device>) -> impl AssetLoader<Data = MetalTexture> {
    assets::texture_loader(async move |asset| {
        device
            .texture(asset.width(), asset.height(), asset.pixels())
            .ok_or_else(|| "Metal texture allocation failed".into())
    })
}
