//! WebGPU rendering of completed IPP Canvas and Camera publications.
#![cfg(any(target_os = "macos", target_arch = "wasm32"))]

mod assets;
#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
pub use browser::BrowserSurface;
#[cfg(target_arch = "wasm32")]
mod web_images;
#[cfg(target_arch = "wasm32")]
pub use web_images::WebImageReservation;

mod camera;
mod camera_commands;
mod camera_images;
mod canvas;
mod canvas_buffers;
mod canvas_device;
mod canvas_images;
mod canvas_scratch;
mod composition;
mod custom_mesh;
mod derived_meshes;
mod device;
#[cfg(feature = "instrumentation")]
mod gpu_timing;
#[cfg(all(feature = "instrumentation", target_arch = "wasm32"))]
pub use gpu_timing::BrowserTiming;
#[cfg(feature = "instrumentation")]
pub use gpu_timing::{GpuFrameTime, GpuPass, GpuTimings};
mod path_masks;
mod paths;
#[cfg(not(target_arch = "wasm32"))]
mod readback;
mod scene;
mod service;
mod shaders;
mod statistics;

pub use service::{FrameSummary, RenderError, WebGpuRenderService};
