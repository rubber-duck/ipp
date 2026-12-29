//! Native Metal rendering of completed IPP World publications.
#![cfg(any(target_os = "macos", target_os = "ios"))]

use ipp_render_scene::analytic_surface;
mod assets;
mod canvas;
mod canvas_batches;
use ipp_render_scene::canvas_damage;
mod canvas_images;
mod composition;
mod custom_mesh;
mod derived_meshes;
mod device;
use ipp_render_scene::lighting;
mod particles;
mod paths;
mod shaders;
mod web_images;

pub use composition::{MetalFrameSummary, MetalPresentation, MetalRenderError, MetalRenderService};

pub use device::MetalWebLayer;
pub use web_images::{MetalWebImage, private_bytes as web_image_private_bytes};

#[cfg(feature = "instrumentation")]
pub use device::gpu_timing::{MetalGpuPass, MetalGpuScope};
