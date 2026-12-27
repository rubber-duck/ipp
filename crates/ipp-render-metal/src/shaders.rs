//! Backend selection and authored paint compilation.

use std::{fmt::Write, rc::Rc};

use ipp_core::services::asset_management::{
    AssetLoader,
    formats::{
        ipp_shader::{IppShaderTarget, lower, validate_paint},
        shader::{ShaderDefinition, ShaderParameterKind},
    },
};
use ipp_render_scene::assets::{self, MAX_PAINT_PARAMETERS};

use crate::{
    custom_mesh,
    device::{Device, Object},
};

pub(super) const BACKEND: &str = "msl";

pub(super) type MetalShader = assets::Shader<Object>;

pub(super) fn loader(device: Rc<Device>) -> impl AssetLoader<Data = MetalShader> {
    assets::shader_loader(async move |definition| {
        if definition.is_paint() {
            compile_paint(&device, definition)
        } else {
            custom_mesh::compile(&device, definition)
        }
    })
}

fn compile_paint(device: &Device, definition: &ShaderDefinition) -> Result<Object, String> {
    let body = &definition
        .backend_source(BACKEND)
        .ok_or("Canvas paint requires an msl or ipp stage")?
        .paint;
    validate_paint(body)?;
    let body = if definition.selects_portable(BACKEND) {
        lower(body, IppShaderTarget::Msl)?
    } else {
        body.clone()
    };
    if definition.parameters.len() > MAX_PAINT_PARAMETERS {
        return Err("Metal Canvas paint exceeds its parameter capacity".into());
    }

    let presentation = definition.recipe.features & 64 != 0;
    let lighting = presentation && definition.recipe.features & 8 != 0;
    let direction = if lighting {
        "canvas_light_direction(raster, scene_lighting, index)"
    } else {
        "float3(0.0f, 0.0f, 1.0f)"
    };
    let radiance = if lighting {
        "canvas_light_radiance(raster, scene_lighting, index)"
    } else {
        "float3(0.0f)"
    };
    let view = if presentation {
        "canvas_view(raster, scene_lighting)"
    } else {
        "float3(0.0f, 0.0f, 1.0f)"
    };
    let count = if lighting {
        "raster.world.w != 0.0 ? int(scene_lighting.ambient_count.w) : 0"
    } else {
        "0"
    };
    let mut source = format!(
        "#define IPP_AUTHORED_PAINT 1\n\
         #define sceneLightDirection(index) {direction}\n\
         #define sceneLightRadiance(index) {radiance}\n\
         float4 ipp_paint(float2 position, float2 size, float4 color, float edge, float4 data,\n\
                          constant float4 *parameters, CanvasRaster raster, constant Lighting &scene_lighting) {{\n\
         float2 ipp_fragment_coord = raster.position.xy;\n\
         float3 viewDirection = {view};\n\
         int sceneLightCount = {count};\n",
    );
    for (index, (name, kind)) in definition.parameters.iter().enumerate() {
        let (ty, lanes) = match kind {
            ShaderParameterKind::F32 => ("float", ".x"),
            ShaderParameterKind::Vec2 => ("float2", ".xy"),
            ShaderParameterKind::Vec3 => ("float3", ".xyz"),
            ShaderParameterKind::Vec4 => ("float4", ""),
            _ => return Err("Metal Canvas paint parameters must be numeric vectors".into()),
        };
        writeln!(source, "{ty} p_{name} = parameters[{index}]{lanes};").expect("writing to string");
    }
    source.push_str(&body);
    source.push_str("\n}\n#undef sceneLightDirection\n#undef sceneLightRadiance\n");
    device.canvas_program(&source)
}
