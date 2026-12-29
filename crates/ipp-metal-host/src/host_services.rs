use std::{path::PathBuf, sync::OnceLock};

use ipp_core::{HostRuntime, OutputRef, WorldPublicationId, WorldViewport};
use ipp_host_session::{
    HostPresentationFailure, HostServices, PresentationCompletion, PresentationDrawSummary,
};
use ipp_protocol::{
    host::presentation::{PresentationError, PresentationSurface},
    world::RuntimeFailureScope,
};
use ipp_render_metal::{MetalPresentation, MetalRenderError, MetalRenderService};
#[cfg(target_os = "macos")]
use ipp_server::presentation::pixel_trace::{PixelOrigin, PixelTrace};
use ipp_server::services::{NativeHostServices, io::FileSystemIoSource};

#[cfg(target_os = "macos")]
use crate::cef::{CefProvider, CefSetup};

#[cfg(target_os = "macos")]
static CEF: OnceLock<CefSetup> = OnceLock::new();
static READ_SOURCES: OnceLock<Vec<(String, PathBuf)>> = OnceLock::new();

#[cfg(target_os = "macos")]
pub(super) fn set_cef(setup: CefSetup) -> Result<(), &'static str> {
    CEF.set(setup)
        .map_err(|_| "Metal Host CEF already configured")
}

pub(super) fn set_read_sources(sources: Vec<(String, PathBuf)>) -> Result<(), &'static str> {
    READ_SOURCES
        .set(sources)
        .map_err(|_| "Metal Host sources already configured")
}

pub(super) struct MetalHostServices {
    #[cfg(target_os = "macos")]
    cef: Option<CefProvider>,
    webkit: Option<crate::webkit::WebKitProvider>,
    native: NativeHostServices,
    renderer: MetalRenderService,
    context: u64,
    recovery_pending: bool,
    observer: ipp_server::presentation::PresentationObserver,
    #[cfg(target_os = "macos")]
    pixel_trace: Option<PixelTrace>,
    #[cfg(feature = "instrumentation")]
    profile: Option<ipp_host_session::FrameGpuCapture>,
    #[cfg(feature = "instrumentation")]
    frame: u64,
    #[cfg(all(target_os = "macos", feature = "instrumentation"))]
    test_recovery_frame: Option<u64>,
}

#[cfg(target_os = "macos")]
impl MetalHostServices {
    pub(super) fn listen(&mut self, ip: std::net::IpAddr) -> std::io::Result<std::net::SocketAddr> {
        self.observer.listen(
            ip,
            "Metal",
            self.renderer.device_name().to_owned(),
            MetalRenderService::MAX_VIEWPORT,
        )
    }
}

impl HostServices for MetalHostServices {
    const NAME: &'static str = "metal";

    fn initialize(
        host: &mut HostRuntime,
        schedulers: &ipp_host_session::services::task_scheduler::TaskSchedulers,
    ) -> Result<Self, String> {
        let native = NativeHostServices::initialize(host, schedulers)?;
        for (prefix, root) in READ_SOURCES.get().into_iter().flatten() {
            let source = FileSystemIoSource::new(prefix, root.clone(), false, schedulers.io())?;
            host.io_mut().register(prefix, source)?;
        }
        let renderer = MetalRenderService::install(host)?;
        #[cfg(target_os = "macos")]
        let cef = CEF
            .get()
            .map(|setup| CefProvider::new(host, setup))
            .transpose()?;
        #[cfg(target_os = "ios")]
        crate::ios::attach_layer(&renderer)?;
        ipp_core::diagnostic!(Info, "[IPP Metal] device={}", renderer.device_name());
        Ok(Self {
            #[cfg(target_os = "macos")]
            cef,
            webkit: crate::webkit::WebKitProvider::initialize(host)?,
            native,
            renderer,
            context: 1,
            recovery_pending: false,
            observer: Default::default(),
            #[cfg(target_os = "macos")]
            pixel_trace: PixelTrace::from_environment(false)?,
            #[cfg(feature = "instrumentation")]
            profile: None,
            #[cfg(feature = "instrumentation")]
            frame: 0,
            #[cfg(all(target_os = "macos", feature = "instrumentation"))]
            test_recovery_frame: crate::presentation_testing::recovery_frame(),
        })
    }

    fn record_frame(&mut self, host: &mut HostRuntime, frame: &ipp_core::HostFrameReport) {
        self.observer.record_frame(host, frame);
    }

    fn presentation_ready(&mut self) -> Result<bool, HostPresentationFailure> {
        Ok(self.observer.active())
    }

    fn gui_input(
        &mut self,
    ) -> Option<&mut ipp_host_session::services::gui_input::GuiHostInputService> {
        self.native.gui_input()
    }

    fn service_resources(&mut self, host: &mut HostRuntime) -> Result<(), String> {
        let actions = self.observer.service_with_html(
            self.renderer.statistics(),
            self.renderer.readback_ms(),
            |world, records| self.renderer.surface_cache_diagnostics(world, records),
            #[cfg(target_os = "macos")]
            |command| {
                self.webkit
                    .as_mut()
                    .ok_or("WebKit is unavailable")?
                    .command(host, command)
            },
            #[cfg(target_os = "ios")]
            |_| Err("Native HTML input unavailable".into()),
        );
        self.recovery_pending |= actions.restore;
        #[cfg(feature = "instrumentation")]
        if let Some(bytes) = actions.cache_budget {
            self.renderer.set_surface_cache_budget(bytes);
        }

        self.native.service_resources(host)?;
        #[cfg(target_os = "macos")]
        if let Some(cef) = &mut self.cef {
            cef.tick(host, &mut self.renderer)?;
        }
        if let Some(webkit) = &mut self.webkit {
            webkit.tick(host, &mut self.renderer);
        }
        Ok(())
    }

    fn presentation_surface(&self) -> Result<PresentationSurface, PresentationError> {
        Ok(PresentationSurface {
            id: 1,
            context: self.context,
            max_width: MetalRenderService::MAX_VIEWPORT,
            max_height: MetalRenderService::MAX_VIEWPORT,
        })
    }

    fn prepare_presentation(
        &mut self,
        host: &mut HostRuntime,
        _: Option<(OutputRef, WorldPublicationId)>,
    ) -> Result<(), HostPresentationFailure> {
        if self.recovery_pending {
            self.observer.invalidate();
            self.renderer
                .recover(host)
                .map_err(|error| HostPresentationFailure {
                    scope: RuntimeFailureScope::Context,
                    message: error.to_string(),
                })?;
            self.context = self
                .context
                .checked_add(1)
                .ok_or_else(|| HostPresentationFailure {
                    scope: RuntimeFailureScope::Context,
                    message: "Metal context identity exhausted".into(),
                })?;
            self.recovery_pending = false;
        }
        Ok(())
    }

    fn configure_presentation(&mut self, viewport: WorldViewport) -> Result<(), PresentationError> {
        self.renderer
            .configure(viewport)
            .map_err(|error| match error {
                MetalRenderError::InvalidViewport => PresentationError::InvalidViewport,
                _ => {
                    self.recovery_pending = true;
                    PresentationError::Unavailable
                }
            })
    }

    #[cfg(feature = "instrumentation")]
    fn render_profile_start(
        &mut self,
        capture: u64,
        host: u64,
        options: ipp_protocol::host::profiling::ProfileRenderOptions,
    ) -> ipp_protocol::host::profiling::ProfileGpuCapability {
        use ipp_protocol::host::profiling::{ProfileGpuCapability, ProfileGpuSampling};

        let (frame, passes) = self.renderer.set_gpu_timing(
            matches!(
                options.gpu,
                ProfileGpuSampling::Frame | ProfileGpuSampling::All
            ),
            matches!(
                options.gpu,
                ProfileGpuSampling::Passes | ProfileGpuSampling::All
            ),
        );
        let capability = if passes {
            ProfileGpuCapability::Timestamps
        } else if frame {
            ProfileGpuCapability::Elapsed
        } else {
            ProfileGpuCapability::Unsupported
        };
        let profile =
            ipp_host_session::FrameGpuCapture::new(capture, host, options.gpu, capability);
        let capability = profile.capability();
        if capability == ProfileGpuCapability::Unsupported && (frame || passes) {
            self.renderer.set_gpu_timing(false, false);
        }
        self.profile = Some(profile);
        capability
    }

    #[cfg(feature = "instrumentation")]
    fn render_profile_stop(
        &mut self,
        capture: u64,
    ) -> ipp_protocol::host::profiling::ProfileGpuCapture {
        self.renderer.set_gpu_timing(false, false);
        self.profile
            .take()
            .expect("active Metal capture")
            .finish(capture)
    }

    #[cfg(feature = "instrumentation")]
    fn render_profile_cancel(&mut self, capture: u64) {
        if self
            .profile
            .as_ref()
            .is_some_and(|profile| profile.matches(capture))
        {
            self.renderer.set_gpu_timing(false, false);
            self.profile = None;
        }
    }

    #[cfg(target_os = "macos")]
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
                MetalPresentation {
                    output,
                    publication,
                    viewport,
                    time,
                },
                completion.capture,
                completion.outputs,
            )
            .map_err(|error| {
                let scope = match error {
                    MetalRenderError::Device(_) => {
                        #[cfg(feature = "instrumentation")]
                        if !reads_pixels && let Some(profile) = &mut self.profile {
                            profile.record(
                                self.context,
                                self.frame,
                                ipp_protocol::host::profiling::ProfileGpuAvailability::ContextLost,
                            );
                        }
                        self.recovery_pending = true;
                        RuntimeFailureScope::Context
                    }
                    _ => RuntimeFailureScope::Draw,
                };
                HostPresentationFailure {
                    scope,
                    message: error.to_string(),
                }
            })?;
        #[cfg(feature = "instrumentation")]
        {
            #[cfg(target_os = "macos")]
            if self.test_recovery_frame == Some(self.frame) {
                self.test_recovery_frame = None;
                self.recovery_pending = true;
            }
            if !reads_pixels && let Some(profile) = &mut self.profile {
                use ipp_protocol::host::profiling::{ProfileGpuAvailability, ProfileGpuScope};
                use ipp_render_metal::MetalGpuScope;

                let availability = frame.gpu_elapsed_ns.map_or(
                    ProfileGpuAvailability::Unsupported,
                    |duration_ns| ProfileGpuAvailability::Available {
                        duration_ns,
                    },
                );
                profile.record(self.context, self.frame, availability);
                profile.drop_records(frame.gpu_dropped);
                for pass in frame.gpu_passes {
                    let scope = match pass.scope {
                        MetalGpuScope::Camera => ProfileGpuScope::Camera,
                        MetalGpuScope::Canvas => ProfileGpuScope::Canvas,
                        MetalGpuScope::CacheRepaint => ProfileGpuScope::CacheRepaint,
                        MetalGpuScope::Composite => ProfileGpuScope::Composite,
                        MetalGpuScope::Shadow => ProfileGpuScope::Shadow,
                        MetalGpuScope::PathMask => ProfileGpuScope::PathMask,
                    };
                    let availability =
                        pass.duration_ns
                            .map_or(ProfileGpuAvailability::Disjoint, |duration_ns| {
                                ProfileGpuAvailability::Available {
                                    duration_ns,
                                }
                            });
                    profile.record_pass(
                        self.context,
                        self.frame,
                        scope,
                        pass.world,
                        pass.surface,
                        availability,
                    );
                }
            }
        }
        self.observer
            .presented(output.world().id(), self.renderer.statistics());
        Ok(PresentationDrawSummary {
            draw_calls: frame.draw_calls,
            triangles: frame.triangles,
            failed_draw_calls: frame.failed_draw_calls,
        })
    }
}
