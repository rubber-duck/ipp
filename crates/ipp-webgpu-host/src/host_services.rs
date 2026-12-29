use ipp_core::{HostRuntime, OutputRef, WorldPublicationId, WorldViewport};
#[cfg(feature = "instrumentation")]
use ipp_host_session::FrameGpuCapture;
use ipp_host_session::{
    HostPresentationFailure, HostServices, PresentationCompletion, PresentationDrawSummary,
    services::{gui_input::GuiHostInputService, task_scheduler::TaskSchedulers},
};
#[cfg(feature = "instrumentation")]
use ipp_protocol::host::profiling::{
    ProfileGpuAvailability, ProfileGpuCapability, ProfileGpuCapture, ProfileGpuSampling,
    ProfileGpuScope, ProfileRenderOptions,
};
use ipp_protocol::{
    host::presentation::{PresentationError, PresentationSurface},
    world::RuntimeFailureScope,
};
#[cfg(feature = "instrumentation")]
use ipp_render_webgpu::{GpuFrameTime, GpuPass};
use ipp_render_webgpu::{RenderError, WebGpuRenderService};
use ipp_server::presentation::pixel_trace::{PixelOrigin, PixelTrace};
use ipp_server::services::NativeHostServices;

use ipp_server::services::io::FileSystemIoSource;
use std::{path::PathBuf, sync::OnceLock};
static READ_SOURCES: OnceLock<Vec<(String, PathBuf)>> = OnceLock::new();

pub(super) fn set_read_sources(sources: Vec<(String, PathBuf)>) -> Result<(), &'static str> {
    READ_SOURCES
        .set(sources)
        .map_err(|_| "WebGPU Host sources already configured")
}

pub(super) struct WebGpuHostServices {
    native: NativeHostServices,
    renderer: WebGpuRenderService,
    context: u64,
    recovery_pending: bool,
    observer: ipp_server::presentation::PresentationObserver,
    pixel_trace: Option<PixelTrace>,
    #[cfg(feature = "instrumentation")]
    profile: Option<FrameGpuCapture>,
    #[cfg(feature = "instrumentation")]
    frame: u64,
}

#[cfg(target_os = "macos")]
impl WebGpuHostServices {
    pub(super) fn listen(&mut self, ip: std::net::IpAddr) -> std::io::Result<std::net::SocketAddr> {
        self.observer.listen(
            ip,
            "WebGPU",
            self.renderer.device_name().to_owned(),
            self.renderer.max_extent(),
        )
    }
}
#[cfg(feature = "instrumentation")]
fn configure_timing(renderer: &mut WebGpuRenderService, sampling: ProfileGpuSampling) -> bool {
    renderer.set_gpu_timing(
        matches!(
            sampling,
            ProfileGpuSampling::Frame | ProfileGpuSampling::All
        ),
        matches!(
            sampling,
            ProfileGpuSampling::Passes | ProfileGpuSampling::All
        ),
    )
}

#[cfg(feature = "instrumentation")]
fn availability(time: GpuFrameTime) -> ProfileGpuAvailability {
    match time {
        GpuFrameTime::Available(duration_ns) => ProfileGpuAvailability::Available {
            duration_ns,
        },
        GpuFrameTime::Disjoint => ProfileGpuAvailability::Disjoint,
        GpuFrameTime::CapacityDropped => ProfileGpuAvailability::CapacityDropped,
        GpuFrameTime::Unavailable => ProfileGpuAvailability::Unsupported,
    }
}

impl HostServices for WebGpuHostServices {
    const NAME: &'static str = "webgpu";

    fn initialize(host: &mut HostRuntime, schedulers: &TaskSchedulers) -> Result<Self, String> {
        let native = NativeHostServices::initialize(host, schedulers)?;
        for (prefix, root) in READ_SOURCES.get().into_iter().flatten() {
            let source = FileSystemIoSource::new(prefix, root.clone(), false, schedulers.io())?;
            host.io_mut().register(prefix, source)?;
        }
        let renderer = WebGpuRenderService::install(host)?;
        ipp_core::diagnostic!(Info, "[IPP WebGPU] device={}", renderer.device_name());
        Ok(Self {
            native,
            renderer,
            context: 1,
            recovery_pending: false,
            observer: Default::default(),
            pixel_trace: PixelTrace::from_environment(false)?,
            #[cfg(feature = "instrumentation")]
            profile: None,
            #[cfg(feature = "instrumentation")]
            frame: 0,
        })
    }

    fn record_frame(&mut self, host: &mut HostRuntime, frame: &ipp_core::HostFrameReport) {
        self.observer.record_frame(host, frame);
    }

    fn presentation_ready(&mut self) -> Result<bool, HostPresentationFailure> {
        Ok(self.observer.active())
    }

    fn gui_input(&mut self) -> Option<&mut GuiHostInputService> {
        self.native.gui_input()
    }

    fn service_resources(&mut self, host: &mut HostRuntime) -> Result<(), String> {
        let actions = self.observer.service(
            self.renderer.statistics(),
            self.renderer.readback_ms(),
            |world, records| self.renderer.surface_cache_diagnostics(world, records),
        );
        self.recovery_pending |= actions.restore;
        #[cfg(feature = "instrumentation")]
        if let Some(bytes) = actions.cache_budget {
            self.renderer.set_surface_cache_budget(bytes);
        }

        self.native.service_resources(host)
    }

    fn presentation_surface(&self) -> Result<PresentationSurface, PresentationError> {
        Ok(PresentationSurface {
            id: 1,
            context: self.context,
            max_width: self.renderer.max_extent(),
            max_height: self.renderer.max_extent(),
        })
    }

    fn prepare_presentation(
        &mut self,
        host: &mut HostRuntime,
        _: Option<(OutputRef, WorldPublicationId)>,
    ) -> Result<(), HostPresentationFailure> {
        if self.recovery_pending {
            self.observer.invalidate();
            let failure = |message| HostPresentationFailure {
                scope: RuntimeFailureScope::Context,
                message,
            };
            self.renderer.recover(host).map_err(failure)?;
            self.context = self
                .context
                .checked_add(1)
                .ok_or_else(|| failure("WebGPU context identity exhausted".into()))?;
            #[cfg(feature = "instrumentation")]
            if let Some(profile) = &self.profile
                && profile.capability() == ProfileGpuCapability::Timestamps
            {
                configure_timing(&mut self.renderer, profile.sampling());
            }
            self.recovery_pending = false;
        }
        Ok(())
    }

    fn configure_presentation(&mut self, viewport: WorldViewport) -> Result<(), PresentationError> {
        self.renderer.configure(viewport).map_err(|e| match e {
            RenderError::InvalidViewport => PresentationError::InvalidViewport,
            RenderError::Device(_) => {
                self.recovery_pending = true;
                PresentationError::Unavailable
            }
            RenderError::Draw(_) => PresentationError::Unavailable,
        })
    }

    #[cfg(feature = "instrumentation")]
    fn render_profile_start(
        &mut self,
        capture: u64,
        host: u64,
        options: ProfileRenderOptions,
    ) -> ProfileGpuCapability {
        let enabled = configure_timing(&mut self.renderer, options.gpu);
        let capability = if enabled {
            ProfileGpuCapability::Timestamps
        } else {
            ProfileGpuCapability::Unsupported
        };
        self.profile = Some(FrameGpuCapture::new(capture, host, options.gpu, capability));
        capability
    }

    #[cfg(feature = "instrumentation")]
    fn render_profile_stop(&mut self, capture: u64) -> ProfileGpuCapture {
        configure_timing(&mut self.renderer, ProfileGpuSampling::Off);
        self.profile
            .take()
            .expect("active WebGPU capture")
            .finish(capture)
    }

    #[cfg(feature = "instrumentation")]
    fn render_profile_cancel(&mut self, capture: u64) {
        if self.profile.as_ref().is_some_and(|p| p.matches(capture)) {
            configure_timing(&mut self.renderer, ProfileGpuSampling::Off);
            self.profile = None;
        }
    }

    fn observe_presentation(&mut self, frame: &ipp_protocol::host::presentation::PresentedFrame) {
        if let Some(trace) = &mut self.pixel_trace {
            trace.observe(frame, PixelOrigin::TopLeft, |origin, size, bytes| {
                self.renderer.read_region(origin, size, bytes)
            });
        }
    }

    fn present(
        &mut self,
        host: &HostRuntime,
        output: OutputRef,
        publication: WorldPublicationId,
        viewport: WorldViewport,
        time: f64,
        completion: PresentationCompletion<'_>,
    ) -> Result<PresentationDrawSummary, HostPresentationFailure> {
        #[cfg(feature = "instrumentation")]
        let reads_pixels = completion.capture.is_some();
        #[cfg(feature = "instrumentation")]
        {
            self.frame = self.frame.saturating_add(1);
        }

        let frame = self
            .renderer
            .draw(
                host,
                output,
                publication,
                viewport,
                time,
                completion.capture,
            )
            .map_err(|e| {
                let scope = if matches!(e, RenderError::Device(_)) {
                    #[cfg(feature = "instrumentation")]
                    if !reads_pixels && let Some(profile) = &mut self.profile {
                        profile.record(
                            self.context,
                            self.frame,
                            ProfileGpuAvailability::ContextLost,
                        );
                    }
                    self.recovery_pending = true;
                    RuntimeFailureScope::Context
                } else {
                    RuntimeFailureScope::Draw
                };
                HostPresentationFailure {
                    scope,
                    message: e.to_string(),
                }
            })?;
        #[cfg(feature = "instrumentation")]
        if !reads_pixels && let Some(profile) = &mut self.profile {
            profile.record(self.context, self.frame, availability(frame.gpu_time.frame));
            profile.drop_records(frame.gpu_time.dropped_passes);
            for (pass, time) in frame.gpu_time.passes {
                let (scope, world, surface) = match pass {
                    GpuPass::Camera => (ProfileGpuScope::Camera, None, None),
                    GpuPass::Canvas(world) => (ProfileGpuScope::Canvas, world, None),
                    GpuPass::Shadow => (ProfileGpuScope::Shadow, None, None),
                    GpuPass::PathMask => (ProfileGpuScope::PathMask, None, None),
                    GpuPass::CacheRepaint(world) => (ProfileGpuScope::CacheRepaint, world, None),
                    GpuPass::Surface(world, surface) => {
                        (ProfileGpuScope::Surface, Some(world), Some(surface))
                    }
                    GpuPass::Composite(world, surface) => {
                        (ProfileGpuScope::Composite, Some(world), Some(surface))
                    }
                };
                profile.record_pass(
                    self.context,
                    self.frame,
                    scope,
                    world,
                    surface,
                    availability(time),
                );
            }
        }

        for observation in completion.outputs {
            observation.publication = if frame.failed == 0 {
                frame.included.get(&observation.output).copied()
            } else {
                None
            };
        }
        self.observer
            .presented(output.world().id(), self.renderer.statistics());
        Ok(PresentationDrawSummary {
            draw_calls: frame.draws,
            triangles: frame.triangles,
            failed_draw_calls: frame.failed,
        })
    }
}
