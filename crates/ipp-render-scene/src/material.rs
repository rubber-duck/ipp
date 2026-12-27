//! Mesh material eligibility and parameter packing shared by Metal and WebGPU.

use std::{collections::BTreeMap, fmt::Write};

use ipp_core::{
    services::asset_management::{
        AssetKey,
        formats::shader::{ShaderDefinition, ShaderParameterKind as Kind},
    },
    systems::render::{PublishedCustomMaterial, PublishedMaterialProperty},
};

/// Separate stage interface declarations from the portable shader body.
pub fn varying_declarations<'a>(
    source: &'a str,
    qualifier: &str,
) -> Result<(String, BTreeMap<&'a str, &'a str>), String> {
    let mut result = String::new();
    let mut varyings = BTreeMap::new();
    for line in source.lines() {
        let mut words = line.split_ascii_whitespace();
        if words.next() == Some(qualifier) {
            let ty = words.next().ok_or("Missing material varying type")?;
            let name = words
                .next()
                .and_then(|name| name.strip_suffix(';'))
                .ok_or("Invalid material varying declaration")?;
            let mut characters = name.chars();
            if !characters
                .next()
                .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
                || !characters.all(|value| value.is_ascii_alphanumeric() || value == '_')
                || varyings.insert(name, ty).is_some()
            {
                return Err("Invalid or repeated material varying name".into());
            }
        } else {
            writeln!(result, "{line}").unwrap();
        }
    }
    Ok((result, varyings))
}

/// Number of four-word records in a numeric parameter.
pub fn record_count(kind: Kind) -> usize {
    match kind {
        Kind::Mat2 => 2,
        Kind::Mat3 => 3,
        Kind::Mat4 => 4,
        _ => 1,
    }
}

/// A custom material that can be used for all of its requested passes.
pub struct MeshParameters<T> {
    /// Packed numeric uniforms in definition order.
    pub values: Vec<[u32; 4]>,
    /// Resolved backend texture views in definition order.
    pub textures: Vec<T>,
    /// Blend without writing depth.
    pub blended: bool,
    /// The chosen program includes the requested shadow pass.
    pub casts_shadows: bool,
}

/// Resolve both passes together. A failed requirement selects the published base
/// material for both. The backend supplies any leading records and texture views.
pub fn resolve<T>(
    definition: &ShaderDefinition,
    material: &PublishedCustomMaterial,
    attributes: u32,
    shadow_available: bool,
    mut values: Vec<[u32; 4]>,
    mut texture: impl FnMut(AssetKey) -> Option<T>,
) -> Option<MeshParameters<T>> {
    let features = definition.recipe.features;
    let blended = material.alpha_mode == 2;
    let casts_shadows = material.casts_shadows && !blended;
    if definition.is_paint()
        || definition.required_attributes & attributes != definition.required_attributes
        || material.receives_light != (features & 8 != 0)
        || (casts_shadows && (features & 16 == 0 || !shadow_available))
    {
        return None;
    }

    let mut textures = Vec::new();
    for (name, kind) in &definition.parameters {
        match material.properties.get(name.as_str())? {
            PublishedMaterialProperty::Resource(Some(key)) if *kind == Kind::Texture2D => {
                textures.push(texture(*key)?);
            }
            PublishedMaterialProperty::Value(value) if Kind::from_value(value).ok()? == *kind => {
                if let Some(floats) = value.floats() {
                    let count = record_count(*kind);
                    for column in floats.chunks(floats.len() / count) {
                        let mut record = [0; 4];
                        for (output, input) in record.iter_mut().zip(column) {
                            *output = input.to_bits();
                        }
                        values.push(record);
                    }
                } else {
                    let word = match value {
                        ipp_core::DynamicValue::I32(value) => *value as u32,
                        ipp_core::DynamicValue::U32(value) => *value,
                        ipp_core::DynamicValue::Bool(value) => u32::from(*value),
                        _ => return None,
                    };
                    values.push([word, 0, 0, 0]);
                }
            }
            _ => return None,
        }
    }

    Some(MeshParameters {
        values,
        textures,
        blended,
        casts_shadows,
    })
}

#[cfg(test)]
#[path = "material_tests.rs"]
mod tests;
