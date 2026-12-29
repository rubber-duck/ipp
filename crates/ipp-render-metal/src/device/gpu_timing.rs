//! Optional Metal command-buffer and stage-boundary timings. Only sampled
//! submissions wait for their own completion. A single capture can reuse its
//! bounded sample buffer because the previous measurements have been resolved.

use super::*;
use ipp_core::{EntityId, WorldRef};
use objc2_foundation::NSRange;
use std::ptr::NonNull;

// Each render encoder takes one start and one end sample.
const MAX_PASSES: usize = 256;
// The C macros MTLCounterDontSample and MTLCounterErrorValue in MTLCounters.h
// are not exported by objc2-metal.
const DONT_SAMPLE: usize = usize::MAX;
const COUNTER_ERROR: u64 = u64::MAX;

/// Encoder boundaries measured by Metal. Direct Surfaces and overlays drawn
/// inside a Camera pass are included in that pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetalGpuScope {
    /// Camera contents, including direct Surfaces.
    Camera,
    /// Canvas output.
    Canvas,
    /// Repaint of a retained image.
    CacheRepaint,
    /// Offscreen color copied to a window drawable.
    Composite,
    /// Shadow depth atlas.
    Shadow,
    /// Retained projected path coverage.
    PathMask,
}

/// Elapsed hardware time from vertex start to fragment end. Render encoders can
/// overlap on tile GPUs, so these measurements cannot be summed as frame time.
#[derive(Clone, Copy, Debug)]
pub struct MetalGpuPass {
    /// Physical encoder role.
    pub scope: MetalGpuScope,
    /// Exact World identity, absent for device-wide work.
    pub world: Option<WorldRef>,
    /// Parent attachment identity for an authored cache repaint.
    pub surface: Option<EntityId>,
    /// Converted elapsed nanoseconds, absent for invalid or disjoint samples.
    pub duration_ns: Option<u64>,
}

#[derive(Default, Clone)]
pub(crate) struct GpuTiming {
    frame: bool,
    buffer: Option<Gpu<dyn MTLCounterSampleBuffer>>,
}

impl GpuTiming {
    pub(crate) fn enabled(&self) -> (bool, bool) {
        (self.frame, self.buffer.is_some())
    }
}

impl Device {
    pub(crate) fn gpu_timing(&self, frame: bool, passes: bool) -> GpuTiming {
        GpuTiming {
            frame: frame && Self::gpu_timing_available(),
            buffer: passes
                .then(|| counter_buffer(&self.0.borrow().gpu))
                .flatten(),
        }
    }
}

fn counter_buffer(device: &Gpu<dyn MTLDevice>) -> Option<Gpu<dyn MTLCounterSampleBuffer>> {
    if !objc2::available!(macos = 11.0, ios = 14.0)
        || !device.supportsCounterSampling(MTLCounterSamplingPoint::AtStageBoundary)
    {
        return None;
    }

    // SAFETY: The availability check covers these immutable Metal constants.
    // They point at process-lifetime NSString instances.
    let (set_name, counter_name) =
        unsafe { (MTLCommonCounterSetTimestamp, MTLCommonCounterTimestamp) };
    let set = device
        .counterSets()?
        .to_vec()
        .into_iter()
        .find(|set| &*set.name() == set_name)?;
    if !set
        .counters()
        .to_vec()
        .iter()
        .any(|counter| &*counter.name() == counter_name)
    {
        return None;
    }

    let descriptor = MTLCounterSampleBufferDescriptor::new();
    descriptor.setCounterSet(Some(&set));
    descriptor.setStorageMode(MTLStorageMode::Shared);
    // SAFETY: This fixed count is nonzero and covers the index pairs below.
    // Allocation failure disables pass sampling without affecting frame timing.
    unsafe { descriptor.setSampleCount(MAX_PASSES * 2) };
    device
        .newCounterSampleBufferWithDescriptor_error(&descriptor)
        .ok()
}

#[derive(Default, Clone, Copy)]
pub(super) struct Clocks {
    cpu: u64,
    gpu: u64,
}

impl Clocks {
    fn sample(device: &Gpu<dyn MTLDevice>) -> Self {
        let mut clocks = Self::default();
        // SAFETY: The distinct timestamp outputs point to initialized, uniquely
        // borrowed fields that live through this synchronous Metal call.
        unsafe {
            device.sampleTimestamps_gpuTimestamp(
                NonNull::from_mut(&mut clocks.cpu),
                NonNull::from_mut(&mut clocks.gpu),
            )
        };
        clocks
    }

    // Metal CPU timestamps are nanoseconds. Scale GPU ticks by simultaneous
    // CPU/GPU samples bracketing the submission, never by Mach timebase ticks.
    // See developer.apple.com/documentation/metal/converting-gpu-timestamps-into-cpu-time.
    fn elapsed(self, end: Self, first: u64, last: u64) -> Option<u64> {
        if self.cpu == 0
            || self.gpu == 0
            || end.cpu <= self.cpu
            || end.gpu <= self.gpu
            || end.cpu == COUNTER_ERROR
            || end.gpu == COUNTER_ERROR
            || first < self.gpu
            || last > end.gpu
            || last <= first
        {
            return None;
        }
        let span = u128::from(end.gpu - self.gpu);
        let scaled = u128::from(last - first) * u128::from(end.cpu - self.cpu);
        ((scaled + span / 2) / span).try_into().ok()
    }
}

#[derive(Default)]
pub(super) struct FrameTiming {
    capture: GpuTiming,
    next: Option<MetalGpuPass>,
    pub(super) results: GpuResults,
}

#[derive(Default)]
pub(crate) struct GpuResults {
    pub(crate) elapsed_ns: Option<u64>,
    pub(crate) passes: Vec<MetalGpuPass>,
    pub(crate) dropped: u64,
}

impl Frame {
    pub(crate) fn enable_gpu_timing(&mut self, timing: &GpuTiming) {
        self.timing.capture = timing.clone();
    }

    pub(crate) fn gpu_scope(
        &mut self,
        scope: MetalGpuScope,
        world: WorldRef,
        surface: Option<EntityId>,
    ) {
        if self.timing.capture.buffer.is_some() {
            self.timing.next = Some(MetalGpuPass {
                scope,
                world: Some(world),
                surface,
                duration_ns: None,
            });
        }
    }
}

impl FrameTiming {
    pub(super) fn enabled(&self) -> bool {
        self.capture.frame || self.capture.buffer.is_some()
    }

    pub(super) fn attach(&mut self, pass: &MTLRenderPassDescriptor, scope: MetalGpuScope) {
        let Some(buffer) = &self.capture.buffer else {
            return;
        };
        let report = self.next.take().unwrap_or(MetalGpuPass {
            scope,
            world: None,
            surface: None,
            duration_ns: None,
        });
        if self.results.passes.len() == MAX_PASSES {
            self.results.dropped += 1;
            return;
        }

        let start = 2 * self.results.passes.len();
        // SAFETY: Slot zero exists on stage-sampling devices. The descriptor
        // and retained shared buffer live through encoding. This pass alone
        // writes its in-bounds pair, with the other stage samples disabled.
        unsafe {
            let slot = pass.sampleBufferAttachments().objectAtIndexedSubscript(0);
            slot.setSampleBuffer(Some(buffer));
            slot.setStartOfVertexSampleIndex(start);
            slot.setEndOfVertexSampleIndex(DONT_SAMPLE);
            slot.setStartOfFragmentSampleIndex(DONT_SAMPLE);
            slot.setEndOfFragmentSampleIndex(start + 1);
        }
        self.results.passes.push(report);
    }

    pub(super) fn start(&self, device: &Gpu<dyn MTLDevice>) -> Option<Clocks> {
        self.capture.buffer.as_ref().map(|_| Clocks::sample(device))
    }

    pub(super) fn resolve(
        &mut self,
        device: &Gpu<dyn MTLDevice>,
        cmd: &Gpu<dyn MTLCommandBuffer>,
        glyphs: Option<&Gpu<dyn MTLCommandBuffer>>,
        start: Option<Clocks>,
    ) {
        let end = start.map(|_| Clocks::sample(device));
        if self.capture.frame {
            let duration = |buffer: &Gpu<dyn MTLCommandBuffer>| {
                let begin = buffer.GPUStartTime();
                let finish = buffer.GPUEndTime();
                (begin > 0. && finish > begin && finish.is_finite()).then_some(finish - begin)
            };
            // The atlas producer precedes the root command buffer on this queue.
            // Count its work without including any idle gap between submissions.
            self.results.elapsed_ns = duration(cmd).map(|seconds| {
                let total = seconds + glyphs.and_then(duration).unwrap_or_default();
                (total * 1e9).round() as u64
            });
        }

        let (Some(buffer), Some(start), Some(end)) = (&self.capture.buffer, start, end) else {
            return;
        };
        let count = self.results.passes.len() * 2;
        if count == 0 {
            return;
        }

        // SAFETY: The command buffer completed successfully and only the
        // reserved indices are read. No subsequent submission has started.
        let Some(data) = (unsafe { buffer.resolveCounterRange(NSRange::new(0, count)) }) else {
            return;
        };
        if data.len() != count * size_of::<MTLCounterResultTimestamp>() {
            return;
        }

        // SAFETY: The immutable NSData owns its resolved bytes for this loop.
        // No API mutates it. Decoding native integers avoids alignment assumptions.
        let bytes = unsafe { data.as_bytes_unchecked() };
        let (samples, _) = bytes.as_chunks::<8>();
        let (pairs, _) = samples.as_chunks::<2>();
        for (report, &[first, last]) in self.results.passes.iter_mut().zip(pairs) {
            report.duration_ns =
                start.elapsed(end, u64::from_ne_bytes(first), u64::from_ne_bytes(last));
        }
    }
}

#[cfg(test)]
#[path = "gpu_timing_tests.rs"]
mod tests;
