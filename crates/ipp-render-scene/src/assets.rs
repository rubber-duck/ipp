//! Renderer-owned assets. Shared decoding and accounting stop at the backend upload.

use std::any::Any;

use ipp_core::{
    HostRuntime, MeshAsset, TextureAsset, WorldPublicationId,
    services::asset_management::{
        Asset, AssetKey, AssetLoadFailure, AssetLoader, AsyncAssetLoader, MAX_SKIN_JOINTS,
        formats::{
            mesh_metadata::MeshMetadata,
            shader::{ShaderDefinition, ShaderParameterKind},
        },
    },
    systems::{
        canvas::CanvasPaintInstance,
        render::{PublishedCustomMaterial, PublishedRenderItem},
    },
};

use crate::mesh::{MeshVertex, mesh_vertices};

/// Retrieve the exact graphics resource retained by the completed publication.
pub fn resource<T: 'static>(
    host: &HostRuntime,
    publication: WorldPublicationId,
    key: u64,
) -> Option<&T> {
    host.publication_resource(publication, AssetKey::from_u64(key))?
        .data()?
        .as_any()
        .downcast_ref()
}

/// Validated CPU data remains available after upload failure or device loss.
pub struct GraphicsAsset<C, G> {
    /// Immutable decoded data or retained mesh metadata.
    pub source: C,
    /// Only present after a successful upload to the current device.
    pub gpu: Option<G>,
    cpu_bytes: usize,
    gpu_bytes: Option<usize>,
}

impl<C: 'static, G: 'static> GraphicsAsset<C, G> {
    /// Borrow the typed allocation only while the exact asset is resident.
    pub fn allocation(host: &HostRuntime, publication: WorldPublicationId, key: u64) -> Option<&G> {
        resource::<Self>(host, publication, key)?.gpu.as_ref()
    }
}

impl<C: 'static, G: 'static> Asset for GraphicsAsset<C, G> {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn decoded(&self) -> &dyn Any {
        &self.source
    }

    fn invalidate_graphics(&mut self) {
        self.gpu = None;
    }

    fn graphics_ready(&self) -> Option<bool> {
        Some(self.gpu.is_some())
    }

    fn graphics_bytes(&self) -> Option<usize> {
        self.gpu_bytes.map(|bytes| {
            if self.gpu.is_some() {
                bytes
            } else {
                0
            }
        })
    }

    fn resident_bytes(&self) -> usize {
        self.cpu_bytes + self.graphics_bytes().unwrap_or(0)
    }
}

fn uploaded<C, G>(
    source: C,
    cpu_bytes: usize,
    gpu_bytes: Option<usize>,
    result: Result<G, String>,
) -> Result<GraphicsAsset<C, G>, AssetLoadFailure<GraphicsAsset<C, G>>> {
    let mut data = GraphicsAsset {
        source,
        gpu: None,
        cpu_bytes,
        gpu_bytes,
    };
    match result {
        Ok(value) => data.gpu = Some(value),
        Err(error) => return Err(AssetLoadFailure::with_decoded(error, data)),
    }
    Ok(data)
}

/// A mesh retains metadata once vertex and index streams have been uploaded.
pub type Mesh<B> = GraphicsAsset<MeshMetadata, B>;
/// Texture decoding retains the pixels in addition to the GPU image.
pub type Texture<T> = GraphicsAsset<TextureAsset, T>;
/// Driver program storage is opaque and excluded from byte counts.
pub type Shader<P> = GraphicsAsset<ShaderDefinition, P>;

/// Pack the same vertex format for both buffer backends.
pub fn mesh_loader<B: 'static>(
    upload: impl AsyncFnOnce(&[MeshVertex], &[u16]) -> Result<B, String> + 'static,
) -> impl AssetLoader<Data = Mesh<B>> {
    AsyncAssetLoader::new(move |mut reader| async move {
        let mesh = MeshAsset::decode_reader(&mut *reader).await?;
        let vertices = mesh_vertices(&mesh)?;
        let result = upload(&vertices, mesh.indices()).await;
        let bytes = size_of_val(vertices.as_slice()) + size_of_val(mesh.indices());
        let metadata = MeshMetadata::from_owned_mesh(mesh);
        let cpu = metadata.resident_bytes();
        uploaded(metadata, cpu, Some(bytes), result)
    })
}

/// Upload the decoded pixel extent without transferring ownership to the backend.
pub fn texture_loader<T: 'static>(
    upload: impl AsyncFnOnce(&TextureAsset) -> Result<T, String> + 'static,
) -> impl AssetLoader<Data = Texture<T>> {
    AsyncAssetLoader::new(move |mut reader| async move {
        let asset = TextureAsset::decode_reader(&mut *reader).await?;
        let result = upload(&asset).await;
        let bytes = asset.pixels().len();
        uploaded(asset, bytes, Some(bytes), result)
    })
}

/// Compile against the current backend after decoding the immutable definition.
pub fn shader_loader<P: 'static>(
    compile: impl AsyncFnOnce(&ShaderDefinition) -> Result<P, String> + 'static,
) -> impl AssetLoader<Data = Shader<P>> {
    AsyncAssetLoader::new(move |mut reader| async move {
        let definition = ShaderDefinition::decode_reader(&mut *reader).await?;
        let result = compile(&definition).await;
        let bytes = definition.resident_bytes();
        uploaded(definition, bytes, None, result)
    })
}

/// Maximum number of numeric vectors bound for one authored Canvas paint.
pub const MAX_PAINT_PARAMETERS: usize = 16;

/// A Canvas program and the matching values for one primitive.
pub struct AuthoredPaint<'a, P> {
    program: &'a P,
    values: [[f32; 4]; MAX_PAINT_PARAMETERS],
    count: usize,
}

/// Borrow only the slots declared by the selected program.
pub struct PaintParameters<'a, P> {
    /// The backend's Canvas pipeline.
    pub program: &'a P,
    /// Validated numeric vectors in declaration order.
    pub values: &'a [[f32; 4]],
}

impl<'a, P> AuthoredPaint<'a, P> {
    /// Bind an authored paint only if every parameter agrees with its program.
    pub fn resolve<G: 'static>(
        host: &'a HostRuntime,
        publication: WorldPublicationId,
        paint: &CanvasPaintInstance,
        select: impl FnOnce(&'a G) -> Option<&'a P>,
    ) -> Option<Self> {
        let shader = resource::<Shader<G>>(host, publication, paint.shader?.to_u64())?;
        if !shader.source.is_paint() {
            return None;
        }
        let program = select(shader.gpu.as_ref()?)?;
        let count = shader.source.parameters.len();
        let mut values = [[0.0; 4]; MAX_PAINT_PARAMETERS];
        for (index, (name, kind)) in shader.source.parameters.iter().enumerate() {
            let (_, value) = paint
                .properties
                .iter()
                .find(|(parameter, _)| parameter.as_ref() == name)?;
            if ShaderParameterKind::from_value(value).ok()? != *kind || value.validate().is_err() {
                return None;
            }
            let floats = value.floats()?;
            values.get_mut(index)?[..floats.len()].copy_from_slice(floats);
        }
        Some(Self {
            program,
            values,
            count,
        })
    }

    /// The program and its initialized parameter slots.
    pub fn parameters(&self) -> PaintParameters<'_, P> {
        PaintParameters {
            program: self.program,
            values: &self.values[..self.count],
        }
    }
}

/// Mesh resources pinned together by a publication. Each pass sees the same pose,
/// validated palette and custom material fallback.
pub struct MeshInputs<'a, B, T, C> {
    /// Decoded base-mesh metadata for culling, lighting and draw statistics.
    pub metadata: &'a MeshMetadata,
    /// Uploaded vertex and index streams.
    pub mesh: &'a B,
    /// Optional second endpoint for pose interpolation.
    pub pose: Option<&'a B>,
    /// Interpolation weight, or zero for a static mesh.
    pub weight: f32,
    /// Empty for rigid geometry. Backends may supply an identity binding.
    pub palette: &'a [[f32; 16]],
    /// Base material image, if requested.
    pub texture: Option<&'a T>,
    /// Successfully resolved custom program and parameters, if available.
    pub custom: Option<C>,
}

impl<'a, B: 'static, T: 'static, C> MeshInputs<'a, B, T, C> {
    /// A missing requested resource or incompatible endpoint suppresses the draw.
    pub fn resolve(
        host: &'a HostRuntime,
        publication: WorldPublicationId,
        published: &'a PublishedRenderItem,
        resolve: impl FnOnce(
            &'a HostRuntime,
            WorldPublicationId,
            &PublishedCustomMaterial,
            u32,
        ) -> Option<C>,
    ) -> Option<Self> {
        let draw = &published.item;
        let base = resource::<Mesh<B>>(host, publication, draw.mesh.asset)?;
        let mesh = base.gpu.as_ref()?;
        let metadata = &base.source;
        let (pose, weight) = if let Some((key, weight)) = draw.pose {
            let pose = resource::<Mesh<B>>(host, publication, key.asset)?;
            if pose.source.vertex_count() != metadata.vertex_count() {
                return None;
            }
            (Some(pose.gpu.as_ref()?), weight)
        } else {
            (None, 0.0)
        };
        let palette = if draw.skinned {
            let last = usize::from(metadata.max_joint_index()?);
            published
                .palette
                .as_deref()
                .filter(|p| last < p.len() && p.len() <= MAX_SKIN_JOINTS)?
        } else {
            &[]
        };
        let texture = match draw.texture {
            Some(key) => Some(Texture::<T>::allocation(host, publication, key.asset)?),
            None => None,
        };
        let custom = published
            .custom
            .as_ref()
            .and_then(|material| resolve(host, publication, material, metadata.attributes()));
        Some(Self {
            metadata,
            mesh,
            pose,
            weight,
            palette,
            texture,
            custom,
        })
    }
}

#[test]
fn decoding_survives_upload_failure_and_device_loss() {
    let Ok(mut asset) = uploaded(42u32, 4, Some(28), Ok(9u8)) else {
        panic!("valid upload failed");
    };
    assert_eq!(asset.graphics_ready(), Some(true));
    assert_eq!(asset.resident_bytes(), 32);

    asset.invalidate_graphics();
    asset.invalidate_graphics();
    assert_eq!(asset.decoded().downcast_ref::<u32>(), Some(&42));
    assert_eq!(asset.graphics_ready(), Some(false));
    assert_eq!(asset.graphics_bytes(), Some(0));
    assert_eq!(asset.resident_bytes(), 4);

    let Err(failure) = uploaded::<_, u8>(42u32, 4, None, Err("compile failed".into())) else {
        panic!("failed upload reported success");
    };
    let decoded = failure.decoded.unwrap();
    assert_eq!(decoded.source, 42);
    assert_eq!(decoded.graphics_ready(), Some(false));
    assert_eq!(decoded.graphics_bytes(), None);
    assert_eq!(decoded.resident_bytes(), 4);
}
