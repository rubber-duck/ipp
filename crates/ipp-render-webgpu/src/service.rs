#[cfg(not(target_arch = "wasm32"))]
use crate::readback::Readback;
use crate::{
    assets,
    device::{Graphics, PALETTE_BYTES, Target},
    statistics::RenderWork,
};
use ipp_core::{HostRuntime, OutputRef, WorldPublicationId, WorldViewport};
#[cfg(not(target_arch = "wasm32"))]
use ipp_render_scene::readback::RgbaReadback;
use ipp_render_scene::statistics::{RenderStatistics, SurfaceCacheDiagnostic};
#[cfg(not(target_arch = "wasm32"))]
use std::collections::VecDeque;
use std::{cell::RefCell, fmt, rc::Rc};

/// A failed submission preserves the Host and its World publications.
#[derive(Debug)]
pub enum RenderError {
    /// The binding exceeds the negotiated extent.
    InvalidViewport,
    /// An unavailable output or unsupported draw.
    Draw(&'static str),
    /// Device allocation, submission or readback failed.
    Device(String),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidViewport => f.write_str("Invalid WebGPU viewport"),
            Self::Draw(m) => f.write_str(m),
            Self::Device(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for RenderError {}

/// GPU work and output provenance for a composed root draw.
#[derive(Default)]
pub struct FrameSummary {
    pub(super) work: RenderWork,
    /// Submitted draw calls.
    pub draws: u32,
    /// Submitted triangle instances.
    pub triangles: u32,
    /// Unavailable draws.
    pub failed: u32,
    /// Timestamp result when sampling ordinary native frames.
    #[cfg(all(feature = "instrumentation", not(target_arch = "wasm32")))]
    pub gpu_time: crate::GpuTimings,
    /// Asynchronous readback for an ordinary instrumented worker frame.
    #[cfg(all(feature = "instrumentation", target_arch = "wasm32"))]
    pub gpu_time: Option<crate::BrowserTiming>,
    /// Output publications that contributed to the rendered frame.
    pub included: std::collections::BTreeMap<OutputRef, WorldPublicationId>,
}

struct Submission {
    gpu: Rc<Graphics>,
    target: Option<Target>,
    white: wgpu::BindGroup,
    identity: wgpu::BindGroup,
    composition: crate::composition::Composition,
    completed: RenderWork,
    readback_ms: f64,
    #[cfg(not(target_arch = "wasm32"))]
    pending: VecDeque<wgpu::SubmissionIndex>,
    #[cfg(all(feature = "instrumentation", not(target_arch = "wasm32")))]
    timer: Option<Rc<crate::gpu_timing::FrameTimer>>,
}

impl Submission {
    #[cfg(not(target_arch = "wasm32"))]
    fn wait_for_capacity(
        gpu: &Graphics,
        pending: &mut VecDeque<wgpu::SubmissionIndex>,
    ) -> Result<(), RenderError> {
        if pending.len() >= 3
            && let Some(oldest) = pending.pop_front()
        {
            #[cfg(feature = "instrumentation")]
            let _wait = ipp_core::profiling::CpuTraceScope::new("WebGpuRenderService.backpressure");
            gpu.wait(oldest).map_err(RenderError::Device)?;
        }

        Ok(())
    }

    fn new(gpu: Rc<Graphics>) -> Result<Self, String> {
        let (white, canvas_white, _) = gpu
            .texture(1, 1, &[255; 4])
            .ok_or("Could not create default texture")?;
        let (_, identity) = gpu.uniform(2, PALETTE_BYTES);
        gpu.check()?;
        let composition = crate::composition::Composition::new(&gpu, canvas_white);
        Ok(Self {
            gpu,
            target: None,
            white,
            identity,
            composition,
            completed: RenderWork::default(),
            readback_ms: 0.0,
            #[cfg(not(target_arch = "wasm32"))]
            pending: VecDeque::new(),
            #[cfg(all(feature = "instrumentation", not(target_arch = "wasm32")))]
            timer: None,
        })
    }
}

/// Owns the WebGPU device, uploaded assets and offscreen targets for one Host.
pub struct WebGpuRenderService {
    #[cfg(not(target_arch = "wasm32"))]
    loaders: Rc<RefCell<Rc<Graphics>>>,
    state: Submission,
}

impl WebGpuRenderService {
    /// Open a verified hardware Metal adapter and register GPU asset loaders.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn install(host: &mut HostRuntime) -> Result<Self, String> {
        Self::with_graphics(host, Rc::new(Graphics::new()?))
    }

    pub(super) fn with_graphics(host: &mut HostRuntime, gpu: Rc<Graphics>) -> Result<Self, String> {
        let state = Submission::new(gpu.clone())?;
        let loaders = Rc::new(RefCell::new(gpu));
        let mesh = loaders.clone();
        host.asset_resources_mut()
            .register_graphics_loader(ipp_core::MESH_TYPE, move || {
                assets::mesh_loader(mesh.borrow().clone())
            })?;
        let texture = loaders.clone();
        host.asset_resources_mut()
            .register_graphics_loader(ipp_core::TEXTURE_TYPE, move || {
                assets::texture_loader(texture.borrow().clone())
            })?;
        let shader = loaders.clone();
        host.asset_resources_mut().register_graphics_loader(
            ipp_core::services::asset_management::formats::shader::SHADER_TYPE,
            move || crate::shaders::loader(shader.borrow().clone()),
        )?;
        Ok(Self {
            #[cfg(not(target_arch = "wasm32"))]
            loaders,
            state,
        })
    }

    /// Work submitted by the last completed draw, including intervening asset uploads.
    pub fn statistics(&self) -> &RenderStatistics {
        &self.state.completed.statistics
    }

    /// Synchronously sample the retained offscreen target immediately after a validated
    /// presentation. This queues only a copy and leaves ordinary capture timing untouched.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_region(
        &mut self,
        origin: [u32; 2],
        size: [u32; 2],
        pixels: &mut [u8],
    ) -> Result<(), RenderError> {
        let state = &mut self.state;
        let target = state.target.as_ref().ok_or(RenderError::InvalidViewport)?;
        let extent = [target.color.width(), target.color.height()];
        let region =
            RgbaReadback::new(extent, origin, size, pixels).ok_or(RenderError::InvalidViewport)?;

        let gpu = &state.gpu;
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let readback = Readback::encode(target, gpu, &mut encoder, region);
        Submission::wait_for_capacity(gpu, &mut state.pending)?;
        let index = gpu.queue.submit([encoder.finish()]);
        readback.complete(gpu, index).map_err(RenderError::Device)?;
        state.pending.clear();
        Ok(())
    }

    /// Time spent awaiting and reading the last successful native pixel capture.
    pub fn readback_ms(&self) -> f64 {
        self.state.readback_ms
    }

    /// Append the last completed frame's Surface cache observations in entity order.
    pub fn surface_cache_diagnostics(
        &self,
        world: ipp_core::WorldId,
        out: &mut Vec<SurfaceCacheDiagnostic>,
    ) {
        self.state.completed.surface_cache_diagnostics(world, out);
    }

    /// Limit optional Canvas image bytes without changing the device's hard pixel budget.
    #[cfg(any(test, feature = "instrumentation"))]
    pub fn set_surface_cache_budget(&mut self, bytes: usize) {
        self.state.composition.cache_budget = bytes;
    }

    /// The hardware backend and device name reported by wgpu.
    pub fn device_name(&self) -> &str {
        &self.state.gpu.name
    }

    /// Limit bounded by both device capability and Host capture memory.
    pub fn max_extent(&self) -> u32 {
        self.state
            .gpu
            .device
            .limits()
            .max_texture_dimension_2d
            .min(4096)
    }

    /// Enable native GPU frame and/or pass timestamps for a bounded diagnostic capture.
    /// Disabling or replacing the device releases all query storage.
    #[cfg(all(feature = "instrumentation", not(target_arch = "wasm32")))]
    pub fn set_gpu_timing(&mut self, frame: bool, passes: bool) -> bool {
        self.state.timer = futures_lite::future::block_on(crate::gpu_timing::FrameTimer::new(
            &self.state.gpu,
            frame,
            passes,
        ));
        self.state.timer.is_some()
    }

    /// Replace a failed device and invalidate its publication-scoped graphics leases.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn recover(&mut self, host: &mut HostRuntime) -> Result<(), String> {
        let gpu = Rc::new(Graphics::new()?);
        let mut replacement = Submission::new(gpu.clone())?;
        replacement.composition.cache_budget = self.state.composition.cache_budget;
        if let Some(previous) = &self.state.target {
            replacement.target = Some(Target::new(
                &gpu,
                [previous.color.width(), previous.color.height()],
            ));
        }
        gpu.check()?;
        self.loaders.replace(gpu);
        self.state = replacement;

        let resources = host.asset_resources_mut();
        let keys: Vec<_> = resources
            .iter()
            .filter(|r| {
                [
                    ipp_core::MESH_TYPE,
                    ipp_core::TEXTURE_TYPE,
                    ipp_core::services::asset_management::formats::shader::SHADER_TYPE,
                ]
                .contains(&r.source().kind)
            })
            .map(|r| r.key())
            .collect();
        for key in keys {
            resources.invalidate_graphics(key);
        }
        Ok(())
    }

    /// Allocate a root target matching the exact selected viewport.
    pub fn configure(&mut self, viewport: WorldViewport) -> Result<(), RenderError> {
        if !(1..=self.max_extent()).contains(&viewport.width)
            || !(1..=self.max_extent()).contains(&viewport.height)
            || !viewport.device_pixel_ratio.is_finite()
            || viewport.device_pixel_ratio <= 0.0
        {
            return Err(RenderError::InvalidViewport);
        }
        let target = Target::new(&self.state.gpu, [viewport.width, viewport.height]);
        self.state.gpu.check().map_err(RenderError::Device)?;
        self.state.composition.damage = None;
        self.state.target = Some(target);
        Ok(())
    }

    /// Compose a selected output and optionally copy tightly packed top-left RGBA8.
    #[cfg_attr(
        all(feature = "instrumentation", target_arch = "wasm32"),
        allow(clippy::too_many_arguments)
    )]
    pub fn draw(
        &mut self,
        host: &HostRuntime,
        output: OutputRef,
        publication: WorldPublicationId,
        viewport: WorldViewport,
        time: f64,
        #[cfg(not(target_arch = "wasm32"))] pixels: Option<&mut [u8]>,
        #[cfg(target_arch = "wasm32")] surface: &crate::BrowserSurface,
        #[cfg(all(feature = "instrumentation", target_arch = "wasm32"))] sample_gpu: bool,
    ) -> Result<FrameSummary, RenderError> {
        #[cfg(feature = "instrumentation")]
        let _profile_context = host.profile_scope();
        #[cfg(feature = "instrumentation")]
        let _draw_allocations = ipp_core::profiling::AllocationScope::render_draw();
        #[cfg(feature = "instrumentation")]
        let _span = ipp_core::profiling::CpuTraceScope::new("WebGpuRenderService.draw");

        let state = &mut self.state;
        let gpu = &state.gpu;
        #[cfg(target_arch = "wasm32")]
        if std::mem::take(&mut gpu.web_images.borrow_mut().invalidated) {
            state.composition.invalidate_web_images();
        }
        let target = state.target.as_ref().ok_or(RenderError::InvalidViewport)?;
        if target.color.width() != viewport.width || target.color.height() != viewport.height {
            return Err(RenderError::InvalidViewport);
        }
        #[cfg(not(target_arch = "wasm32"))]
        let pixels = pixels
            .map(|dst| {
                let size = [viewport.width, viewport.height];
                RgbaReadback::new(size, [0; 2], size, dst).ok_or(RenderError::InvalidViewport)
            })
            .transpose()?;

        #[cfg(feature = "instrumentation")]
        let encode = ipp_core::profiling::CpuTraceScope::new("WebGpuRenderService.encode");
        #[cfg(feature = "instrumentation")]
        let mut encoder = crate::device::FrameEncoder::new(
            &gpu.device,
            #[cfg(not(target_arch = "wasm32"))]
            state.timer.as_ref().filter(|_| pixels.is_none()),
            #[cfg(target_arch = "wasm32")]
            if sample_gpu {
                surface.timer()
            } else {
                None
            },
        );
        #[cfg(not(feature = "instrumentation"))]
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let mut summary = state.composition.draw(
            gpu,
            host,
            target,
            &mut encoder,
            &state.white,
            &state.identity,
            output,
            publication,
            time,
        )?;
        #[cfg(feature = "instrumentation")]
        drop(encode);

        #[cfg(feature = "instrumentation")]
        let (encoder, timing) = encoder.finish();
        #[cfg(target_arch = "wasm32")]
        {
            surface.present(target, encoder)?;
            #[cfg(feature = "instrumentation")]
            if let Some(sample) = timing {
                summary.gpu_time = Some(crate::BrowserTiming::resolve(sample, gpu));
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            #[cfg(feature = "instrumentation")]
            let mut encoder = encoder;
            let capture = pixels.map(|region| Readback::encode(target, gpu, &mut encoder, region));
            Submission::wait_for_capacity(gpu, &mut state.pending)?;

            let index = {
                #[cfg(feature = "instrumentation")]
                let _submit = ipp_core::profiling::CpuTraceScope::new("WebGpuRenderService.submit");
                gpu.queue.submit([encoder.finish()])
            };
            if let Some(capture) = capture {
                #[cfg(feature = "instrumentation")]
                let _readback =
                    ipp_core::profiling::CpuTraceScope::new("WebGpuRenderService.readback");
                let started = std::time::Instant::now();
                capture.complete(gpu, index).map_err(RenderError::Device)?;
                state.readback_ms = started.elapsed().as_secs_f64() * 1_000.0;
                state.pending.clear();
            } else {
                #[cfg(feature = "instrumentation")]
                if let Some(sample) = timing {
                    summary.gpu_time = sample.read(gpu, index).map_err(RenderError::Device)?;
                    state.pending.clear();
                } else {
                    state.pending.push_back(index);
                }
                #[cfg(not(feature = "instrumentation"))]
                state.pending.push_back(index);
            }
        }
        gpu.check().map_err(RenderError::Device)?;
        summary.work.statistics.uploaded_bytes = gpu.uploads.take();
        state.completed = std::mem::take(&mut summary.work);
        Ok(summary)
    }
}
