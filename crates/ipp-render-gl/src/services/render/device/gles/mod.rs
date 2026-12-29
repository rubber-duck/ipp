use std::ffi::{CStr, c_void};
use std::marker::PhantomData;
use std::ptr;
use std::rc::Rc;

use super::RenderDevice;
pub use super::{GuiRecord, GuiRecordKind};
use super::{SurfacePathDescriptor, SurfacePathInstance};
use crate::RenderError;

#[cfg(all(test, feature = "instrumentation"))]
mod gl_call_tests;
#[cfg(feature = "instrumentation")]
mod gpu_queries;

mod completion_fences;
mod dma_buf;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod external_image;
#[cfg(target_os = "macos")]
mod io_surface;
mod offscreen;
pub use dma_buf::GlesDmaBufImport;
#[cfg(target_os = "linux")]
pub use dma_buf::{GlesDmaBufFormat, GlesDmaBufImage, GlesDmaBufPlane};
#[cfg(target_os = "macos")]
pub use io_surface::{GlesIOSurfaceImage, GlesIOSurfaceImport};

mod custom;
mod lighting;
mod linear_target;
mod provoking_vertex;
mod submission;
mod surface;
mod surface_cache;
mod targets;
mod texture_readback;
pub use texture_readback::GlesTextureReadback;
mod uniform_values;
pub use surface_cache::GlesSurfaceCacheTarget;

const VERTEX_SHADER: u32 = 0x8B31;
const FRAGMENT_SHADER: u32 = 0x8B30;
const COMPILE_STATUS: u32 = 0x8B81;
const LINK_STATUS: u32 = 0x8B82;
const INFO_LOG_LENGTH: u32 = 0x8B84;
const ARRAY_BUFFER: u32 = 0x8892;
const ELEMENT_ARRAY_BUFFER: u32 = 0x8893;
const STATIC_DRAW: u32 = 0x88E4;
const DYNAMIC_DRAW: u32 = 0x88E8;
const FLOAT: u32 = 0x1406;
const UNSIGNED_SHORT: u32 = 0x1403;
const TRIANGLES: u32 = 0x0004;

mod loader;
use loader::Functions;

/// Native GLES 3 binding with no context, window or translation-shim dependency.
///
/// The embedding host supplies a current context and function loader. The device
/// deliberately cannot move between threads. Surface binding/presentation and
/// detection of context destruction belong to the host.
pub struct GlesRenderDevice {
    gl: Functions,
    provoking_vertex: Option<provoking_vertex::ProvokingVertex>,
    offscreen: offscreen::OffscreenFrames,
    completion_fences: std::collections::BTreeMap<u64, *mut c_void>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    texture_extents: std::collections::BTreeMap<u32, (u32, u32)>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    external_image_copy: Option<external_image::GlesExternalImageCopy>,
    readbacks: Vec<std::rc::Weak<std::cell::RefCell<Option<texture_readback::ReadbackStorage>>>>,
    #[cfg(feature = "instrumentation")]
    gpu_queries: super::gpu_queries::GpuQueryPool<gpu_queries::GlesGpuQueries>,
    parameter_buffer: u32,
    /// Shared IPP sampler (linear, clamp-to-edge) for portable programs; zero until first use.
    portable_sampler: u32,
    parameter_capacity: usize,
    max_parameter_bytes: usize,
    max_parameter_textures: usize,
    submission: submission::GlesSubmissionState,
    instance_buffer: u32,
    instance_capacity: usize,
    instance_count: i32,
    linear_target: Option<linear_target::GlesLinearTarget>,
    presentation_target: Option<targets::GlesTarget>,
    root_scissor: Option<[u32; 4]>,
    max_viewport: [i32; 2],
    max_texture_size: u32,
    max_renderbuffer_size: u32,
    error_checks: super::error_checks::RenderDeviceErrorChecks,
    /// `glGetGraphicsResetStatus` for contexts that report loss by reset
    /// notification; unchecked frame ends query it instead of the error state.
    reset_status: Option<unsafe extern "system" fn() -> u32>,
    /// Framebuffer, viewport and depth-write state known to match the context.
    targets: targets::GlesTargetState,
    surface_quad_vao: u32,
    surface_instance_scratch: Vec<[f32; 16]>,
    /// Pixel size that Surface antialiasing derives from: the drawing buffer,
    /// a bound Surface cache target or a bound glyph atlas page.
    surface_viewport: [f32; 2],
    surface_cache_target: Option<surface_cache::GlesSurfaceCacheBinding>,
    _thread: PhantomData<Rc<()>>,
    shadow_target: Option<targets::GlesTarget>,
    glyph_atlas_target: Option<(targets::GlesTarget, [f32; 2])>,
}

/// Native linked program with cached pass-specific uniform locations.
pub struct GlesRenderProgram {
    uniform_flat_outputs: bool,
    id: u32,
    parameters: u32,
    alpha_mode: i32,
    alpha_cutoff: i32,
    parameter_locations: std::cell::RefCell<std::collections::BTreeMap<String, i32>>,
    mvp: i32,
    material: i32,
    transparency: i32,
    lighting: lighting::GlesLightingLocations,
    uniforms: std::cell::RefCell<super::uniform_cache::RenderUniformCache>,
    /// Per-draw uniform values last uploaded to this program.
    values: std::cell::RefCell<uniform_values::GlesUniformValues>,
    joints: i32,
    pose_weight: i32,
    texture: i32,
}

/// Native vertex array and its exclusively owned buffers.
pub struct GlesRenderMesh {
    vao: u32,
    buffers: [u32; 2],
    indices: i32,
    color: u32,
    normal: u32,
    skin: [u32; 2],
    uv: u32,
    weight: u32,
}

/// Native vertex array and buffer holding one Surface's retained GUI records.
pub struct GlesGuiBatch {
    pub(crate) vao: u32,
    pub(crate) vbo: u32,
    pub(crate) kind: GuiRecordKind,
    /// Allocated records.
    pub(crate) capacity: usize,
    /// First record the vertex array's attribute pointers address: instanced draws
    /// have no base instance, so a draw from another record repoints them.
    pub(crate) based: std::cell::Cell<usize>,
}

/// Native texture and framebuffer for one glyph atlas page.
pub struct GlesGlyphAtlasPage {
    pub(crate) texture: u32,
    pub(crate) framebuffer: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

pub struct GlesSurfacePath {
    texture: u32,
    band_texture: u32,
    vao: u32,
    curve_texels: u32,
    curve_scale: f32,
    texture_width: i32,
    texture_height: usize,
    curve_kind: u32,
    band_count: u32,
    band_width: i32,
    band_height: usize,
    band_kind: u32,
}

/// Native vertex array and buffer holding one retained analytic instance stream.
pub struct GlesSurfaceInstances {
    vao: u32,
    vbo: u32,
    count: i32,
}

mod commands;
mod device_setup;
