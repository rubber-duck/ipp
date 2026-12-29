//! Map WebGPU worker timestamps to the issuing Host without blocking the event loop.

use super::webgpu::{CONTEXT, RenderSurfaceService};
use ipp_host_session::FrameGpuCapture;
use ipp_protocol::host::profiling::{
    ProfileGpuAvailability, ProfileGpuCapability, ProfileGpuCapture, ProfileGpuSampling,
    ProfileGpuScope, ProfileRenderOptions,
};
use ipp_render_webgpu::{BrowserTiming, GpuFrameTime, GpuPass};
use std::{cell::RefCell, rc::Rc};

pub(super) struct RenderProfileCapture {
    id: u64,
    results: Rc<RefCell<FrameGpuCapture>>,
}

impl RenderSurfaceService {
    pub(crate) fn profile_start(
        &mut self,
        capture: u64,
        host: u64,
        options: ProfileRenderOptions,
    ) -> ProfileGpuCapability {
        let capability =
            if options.gpu != ProfileGpuSampling::Off && self.canvas.supports_gpu_timing() {
                ProfileGpuCapability::Timestamps
            } else {
                ProfileGpuCapability::Unsupported
            };
        let results = FrameGpuCapture::new(capture, host, options.gpu, capability);
        self.profile = Some(RenderProfileCapture {
            id: capture,
            results: Rc::new(RefCell::new(results)),
        });
        capability
    }

    pub(crate) fn profile_stop(&mut self, capture: u64) -> ProfileGpuCapture {
        let profile = self.profile.take().expect("active WebGPU capture");
        Rc::into_inner(profile.results)
            .expect("only weak references may escape a capture")
            .into_inner()
            .finish(capture)
    }

    pub(crate) fn profile_cancel(&mut self, capture: u64) {
        if self.profile.as_ref().is_some_and(|p| p.id == capture) {
            self.profile = None;
        }
    }
}

impl RenderProfileCapture {
    pub(super) fn enabled(&self) -> bool {
        self.results.borrow().capability() == ProfileGpuCapability::Timestamps
    }

    pub(super) fn submit(&self, frame: u64, timing: BrowserTiming) {
        // Copy World incarnation, composition and Surface identity now. They
        // may no longer be present by the time the browser maps the buffer.
        let mut results = self.results.borrow_mut();
        results.record(CONTEXT, frame, ProfileGpuAvailability::Pending);
        if matches!(
            results.sampling(),
            ProfileGpuSampling::Passes | ProfileGpuSampling::All
        ) {
            results.drop_records(timing.dropped_passes());
            for pass in timing.passes() {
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
                results.record_pass(
                    CONTEXT,
                    frame,
                    scope,
                    world,
                    surface,
                    ProfileGpuAvailability::Pending,
                );
            }
        }
        drop(results);

        // A stopped or cancelled generation can never be revived by a late
        // callback. The worker does not need to poll or wait for the GPU.
        let capture = self.id;
        let pending = Rc::downgrade(&self.results);
        timing.read(move |times| {
            if let Some(results) = pending.upgrade() {
                results.borrow_mut().resolve_pending(
                    capture,
                    CONTEXT,
                    frame,
                    availability(times.frame),
                    times.passes.into_iter().map(|(_, time)| availability(time)),
                );
            }
        });
    }
}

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
