//! Resolve immutable mesh resources and batch draws with identical bindings.

use ipp_core::{HostRuntime, RenderItem, WorldPublicationId};

use super::{DrawResources, IDENTITY, MetalFrameSummary};
use crate::{
    assets::{MetalMesh, MetalTexture, asset},
    custom_mesh::CustomDraw,
    device::{Blend, Frame, Material, MeshBuffers, MeshStreams, Object},
    lighting::Lighting,
};

pub(super) fn submit_generated(
    draw: &mut DrawResources<'_>,
    mesh: &crate::derived_meshes::DerivedMesh,
    model: [f32; 16],
    view: [f32; 16],
    color: [f32; 4],
    custom: Option<CustomDraw<'_>>,
) {
    let mut material = Material {
        clip_from_mesh: ipp_core::math::multiply(view, model),
        world_from_mesh: model,
        color,
        options: [0.0, mesh.vertex_mode, 0.0, 0.0],
        surface: [0.0; 4],
        effects: [0.0; 4],
    };
    let blend = if let Some(custom) = &custom {
        custom.configure(&mut material);
        material.surface[3] = 1.0;
        custom.blend
    } else if color[3] < 1.0 {
        Blend::Alpha
    } else {
        Blend::Opaque
    };
    let bindings = MeshBindings {
        mesh: &mesh.buffers,
        pose: None,
        texture: None,
        palette: std::slice::from_ref(&IDENTITY),
        triangles: mesh.triangles,
        blend,
        custom,
        selected_lights: None,
    };
    bindings.submit(draw.frame, &[material], draw.summary, None);
}

pub(super) struct MeshBindings<'a> {
    pub(super) mesh: &'a MeshBuffers,
    pub(super) pose: Option<&'a MeshBuffers>,
    texture: Option<&'a Object>,
    pub(super) palette: &'a [[f32; 16]],
    triangles: u32,
    pub(super) blend: Blend,
    pub(super) custom: Option<CustomDraw<'a>>,
    pub(super) selected_lights: Option<Box<Lighting>>,
}

impl MeshBindings<'_> {
    pub(super) fn matches(&self, other: &Self) -> bool {
        std::ptr::eq(self.mesh, other.mesh)
            && self.pose.map(std::ptr::from_ref) == other.pose.map(std::ptr::from_ref)
            && self.texture.map(std::ptr::from_ref) == other.texture.map(std::ptr::from_ref)
            && std::ptr::eq(self.palette, other.palette)
            && self.blend == other.blend
            && self.selected_lights == other.selected_lights
            && match (&self.custom, &other.custom) {
                (None, None) => true,
                (Some(left), Some(right)) => left.matches(right),
                _ => false,
            }
    }

    pub(super) fn submit(
        &self,
        frame: &mut Frame,
        instances: &[Material],
        summary: &mut MetalFrameSummary,
        default_lights: Option<&Lighting>,
    ) {
        if let Some(lighting) = &self.selected_lights {
            frame.lighting(lighting);
        }
        let instance_count = instances.len() as u32;
        if frame.draw(
            MeshStreams {
                mesh: self.mesh,
                pose: self.pose,
                joints: self.palette,
            },
            self.texture,
            instances,
            self.blend,
            self.custom.as_ref().map(CustomDraw::parameters),
        ) {
            summary.draw_calls = summary.draw_calls.saturating_add(1);
            summary.triangles = summary
                .triangles
                .saturating_add(self.triangles.saturating_mul(instance_count));
        } else {
            summary.failed_draw_calls = summary.failed_draw_calls.saturating_add(instance_count);
        }

        if self.selected_lights.is_some()
            && let Some(lighting) = default_lights
        {
            frame.lighting(lighting);
        }
    }
}

pub(super) fn mesh_draw<'a>(
    host: &'a HostRuntime,
    publication: WorldPublicationId,
    view: [f32; 16],
    placement: [f32; 16],
    draw: &RenderItem,
    palette: Option<&'a [[f32; 16]]>,
) -> Option<(MeshBindings<'a>, Material)> {
    let mesh = asset::<MetalMesh>(host, publication, draw.mesh.asset)?;
    let buffers = mesh.buffers.as_ref()?;
    let (target, weight) = if let Some((key, weight)) = draw.pose {
        let target = asset::<MetalMesh>(host, publication, key.asset)?;
        if target.metadata.vertex_count() != mesh.metadata.vertex_count() {
            return None;
        }
        (Some(target.buffers.as_ref()?), weight)
    } else {
        (None, 0.0)
    };
    let palette = if draw.skinned {
        let palette = palette?;
        let maximum = usize::from(mesh.metadata.max_joint_index()?);
        if maximum >= palette.len() {
            return None;
        }
        palette
    } else {
        std::slice::from_ref(&IDENTITY)
    };
    let texture = match draw.texture {
        Some(key) => Some(
            asset::<MetalTexture>(host, publication, key.asset)?
                .texture
                .as_ref()?,
        ),
        None => None,
    };
    let model = ipp_core::math::multiply(placement, draw.model);
    let material = Material {
        clip_from_mesh: ipp_core::math::multiply(view, model),
        world_from_mesh: model,
        color: [draw.material.r, draw.material.g, draw.material.b, 1.0],
        options: [
            weight,
            u8::from(draw.skinned) as f32,
            u8::from(draw.texture_weights) as f32,
            u8::from(draw.solid_fallback) as f32,
        ],
        effects: [
            f32::from(draw.pbr.is_some_and(|pbr| pbr.receive_shadows)),
            0.0,
            0.0,
            f32::from(texture.is_some()),
        ],
        surface: draw.pbr.map_or([0.0; 4], |material| {
            [
                material.metallic,
                material.roughness,
                1.0,
                f32::from(draw.normals),
            ]
        }),
    };
    let bindings = MeshBindings {
        mesh: buffers,
        pose: target,
        texture,
        palette,
        triangles: (mesh.metadata.index_count() / 3) as u32,
        blend: Blend::Opaque,
        custom: None,
        selected_lights: None,
    };
    Some((bindings, material))
}
