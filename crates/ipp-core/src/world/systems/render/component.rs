//! Per-entity mesh, material and texture declarations.

use ipp_schema_derive::{SchemaComponent, SchemaDefault};
use std::sync::Arc;

/// Opaque, single-sided linear-light RGB factor.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, SchemaComponent, SchemaDefault)]
pub struct UnlitMaterial {
    /// Linear red factor in 0..=1.
    #[default_value(1.0)]
    pub r: f32,
    /// Linear green factor in 0..=1.
    #[default_value(1.0)]
    pub g: f32,
    /// Linear blue factor in 0..=1.
    #[default_value(1.0)]
    pub b: f32,
}

impl crate::components::schema::ComponentLifecycle for UnlitMaterial {
    fn validate(&self) -> Result<(), crate::ErrorReason> {
        if [self.r, self.g, self.b]
            .iter()
            .all(|value| value.is_finite() && (0.0..=1.0).contains(value))
        {
            Ok(())
        } else {
            Err(crate::ErrorReason::InvalidValue)
        }
    }
}

/// Named immutable mesh and per-entity variant selection.
#[repr(C)]
#[derive(Clone, Debug, Default, PartialEq, SchemaComponent)]
pub struct MeshInstance {
    /// Owned source URI; empty means no selection.
    pub source: Arc<str>,
    /// Per-entity mesh variant.
    pub variant: u32,
}

impl crate::components::schema::ComponentLifecycle for MeshInstance {
    fn required_components() -> &'static [u16] {
        &[crate::ComponentValue::BOUNDING_GEOMETRY]
    }

    crate::components::lifecycle::asset_fields!(validate crate::MESH_TYPE);
}

/// Legacy base-color texture selection; prefer `BaseColorTexture`.
/// Ignored for rendering when `BaseColorTexture` is also present.
#[repr(C)]
#[derive(Clone, Debug, Default, PartialEq, SchemaComponent)]
pub struct UnlitTexture {
    /// Owned source URI; empty means no selection.
    pub source: Arc<str>,
    /// Per-entity texture variant.
    pub variant: u32,
}

impl crate::components::schema::ComponentLifecycle for UnlitTexture {
    crate::components::lifecycle::asset_fields!(validate crate::TEXTURE_TYPE);
}

/// Optional immutable base-color image for either PBR or unlit shading.
#[repr(C)]
#[derive(Clone, Debug, Default, PartialEq, SchemaComponent)]
pub struct BaseColorTexture {
    /// Owned source URI; empty means no selection.
    pub source: Arc<str>,
    /// Per-entity texture variant.
    pub variant: u32,
}

impl crate::components::schema::ComponentLifecycle for BaseColorTexture {
    crate::components::lifecycle::asset_fields!(validate crate::TEXTURE_TYPE);
}
