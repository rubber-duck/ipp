//! Frame and pass timestamps. Some Metal adapters expose timestamps only at
//! render-pass boundaries. Measure the envelope of *all* passes in that case.
//! Queue uploads, profiler copies and explicit pixel readbacks are outside it.

use crate::device::Graphics;
use ipp_core::{EntityId, WorldRef};
use std::rc::Rc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc;

const MAX_PASS_QUERIES: u32 = 512;

/// A single WebGPU render pass. No individual Surface attribution is possible
/// when several Surfaces or Camera geometry are encoded into one pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuPass {
    /// Camera geometry, plots or multiple Surfaces rendered together.
    Camera,
    /// Canvas composition, optionally owned by one World.
    Canvas(Option<WorldRef>),
    /// A single Surface drawn directly.
    Surface(WorldRef, EntityId),
    /// A single Surface composited from an image.
    Composite(WorldRef, EntityId),
    /// Refresh of a cached image, optionally owned by one World.
    CacheRepaint(Option<WorldRef>),
    /// A spotlight shadow tile.
    Shadow,
    /// Rasterization of reusable path samples.
    PathMask,
}

impl GpuPass {
    pub(super) fn cached(&mut self) {
        if let Self::Surface(world, surface) = *self {
            *self = Self::Composite(world, surface);
        }
    }
}

/// Results for a single submission, ordered by command encoding.
#[derive(Default)]
pub struct GpuTimings {
    /// Encoder duration or envelope of all render passes on pass-only devices.
    pub frame: GpuFrameTime,
    /// Requested individual intervals with their original pass identities.
    pub passes: Vec<(GpuPass, GpuFrameTime)>,
    /// Additional passes that exceeded the device-side query pool.
    pub dropped_passes: u64,
}

/// Result of an instrumented frame or pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GpuFrameTime {
    /// Timing was not requested or could not be collected.
    #[default]
    Unavailable,
    /// Elapsed device time in nanoseconds.
    Available(u64),
    /// A counter was invalid or the clock reset.
    Disjoint,
    /// The frame required more timestamp slots than the bounded query pool.
    CapacityDropped,
}

pub(super) fn features(available: wgpu::Features) -> wgpu::Features {
    if available.contains(wgpu::Features::TIMESTAMP_QUERY) {
        available
            & (wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS)
    } else {
        wgpu::Features::empty()
    }
}

/// One slot of a bounded query pool. Each submission holds a reference
/// until the readback has finished, including after a worker capture stops.
pub(super) struct FrameTimer {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    encoder_writes: bool,
    passes: bool,
}

impl FrameTimer {
    pub async fn new(gpu: &Graphics, frame: bool, passes: bool) -> Option<Rc<Self>> {
        let device = &gpu.device;
        let features = device.features();
        if !(frame || passes) || !features.contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }

        let encoder_writes =
            frame && features.contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
        let count = u32::from(encoder_writes) * 2
            + if passes || !encoder_writes {
                MAX_PASS_QUERIES
            } else {
                0
            };
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("IPP frame timestamp storage"),
                size: u64::from(count) * u64::from(wgpu::QUERY_SIZE),
                usage,
                mapped_at_creation: false,
            })
        };

        // A rejected diagnostic allocation must leave normal drawing usable.
        gpu.upload(|| {
            Some(Rc::new(Self {
                queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: Some("IPP frame timestamps"),
                    ty: wgpu::QueryType::Timestamp,
                    count,
                }),
                resolve: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
                readback: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
                encoder_writes,
                passes,
            }))
        })
        .await
        .ok()
    }
}

/// The composition code uses this in place of a plain encoder only in an
/// instrumentation build. All rendering goes through begin_render_pass, including
/// nested outputs, shadow tiles and mask generation.
pub(super) struct FrameEncoder {
    encoder: wgpu::CommandEncoder,
    sample: Option<FrameSample>,
}

impl FrameEncoder {
    pub fn new(device: &wgpu::Device, timer: Option<&Rc<FrameTimer>>) -> Self {
        let mut encoder = device.create_command_encoder(&Default::default());
        let sample = timer.map(|timer| {
            if timer.encoder_writes {
                encoder.write_timestamp(&timer.queries, 0);
            }
            let mut times = GpuTimings::default();
            if Rc::strong_count(timer) > 1 {
                // All worker slots are still mapping. Keep counting missed
                // passes without writing to a busy buffer or stalling a frame.
                times.frame = GpuFrameTime::CapacityDropped;
            }
            FrameSample {
                timer: timer.clone(),
                times,
                count: 0,
            }
        });
        Self {
            encoder,
            sample,
        }
    }

    pub fn begin_render_pass(
        &mut self,
        desc: &wgpu::RenderPassDescriptor<'_>,
        scope: GpuPass,
    ) -> wgpu::RenderPass<'_> {
        let Some(sample) = self
            .sample
            .as_mut()
            .filter(|s| s.timer.passes || !s.timer.encoder_writes)
        else {
            return self.encoder.begin_render_pass(desc);
        };

        if sample.count == MAX_PASS_QUERIES || sample.times.frame == GpuFrameTime::CapacityDropped {
            if sample.timer.passes {
                sample.times.dropped_passes = sample.times.dropped_passes.saturating_add(1);
            }
            if !sample.timer.encoder_writes {
                sample.times.frame = GpuFrameTime::CapacityDropped;
            }
            return self.encoder.begin_render_pass(desc);
        }

        let start = sample.count + u32::from(sample.timer.encoder_writes);
        sample.count += 2;
        if sample.timer.passes {
            sample.times.passes.push((scope, GpuFrameTime::Unavailable));
        }
        self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            timestamp_writes: Some(wgpu::RenderPassTimestampWrites {
                query_set: &sample.timer.queries,
                beginning_of_pass_write_index: Some(start),
                end_of_pass_write_index: Some(start + 1),
            }),
            ..desc.clone()
        })
    }

    pub fn finish(mut self) -> (wgpu::CommandEncoder, Option<FrameSample>) {
        if let Some(sample) = &mut self.sample
            && sample.timer.encoder_writes
        {
            self.encoder
                .write_timestamp(&sample.timer.queries, sample.count + 1);
            sample.count += 2;
        }
        (self.encoder, self.sample)
    }
}

pub(super) struct FrameSample {
    timer: Rc<FrameTimer>,
    times: GpuTimings,
    count: u32,
}

impl FrameSample {
    fn bytes(&self) -> u64 {
        u64::from(self.count) * u64::from(wgpu::QUERY_SIZE)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn read(
        mut self,
        gpu: &Graphics,
        index: wgpu::SubmissionIndex,
    ) -> Result<GpuTimings, String> {
        let _span = ipp_core::profiling::CpuTraceScope::new("WebGpuRenderService.timestamps");
        // On Apple GPUs a blit resolving counters in the rendering command
        // buffer can see the previous submission's fragment-end sample. Wait
        // for every stage to finish before submitting the diagnostic copy.
        gpu.wait(index)?;
        if self.count == 0 {
            return Ok(self.times);
        }

        let mut copy = gpu.device.create_command_encoder(&Default::default());
        self.resolve(&mut copy);
        let index = gpu.queue.submit([copy.finish()]);

        let (tx, rx) = mpsc::sync_channel(1);
        let slice = self.timer.readback.slice(..self.bytes());
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        gpu.wait(index)?;
        if !matches!(rx.try_recv(), Ok(Ok(()))) {
            self.timer.readback.unmap();
            return Ok(self.times);
        }

        self.collect(gpu.queue.get_timestamp_period());
        Ok(self.times)
    }

    fn resolve(&self, copy: &mut wgpu::CommandEncoder) {
        if self.count > 0 {
            copy.resolve_query_set(&self.timer.queries, 0..self.count, &self.timer.resolve, 0);
            copy.copy_buffer_to_buffer(
                &self.timer.resolve,
                0,
                &self.timer.readback,
                0,
                self.bytes(),
            );
        }
    }

    fn collect(&mut self, period: f32) {
        let slice = self.timer.readback.slice(..self.bytes());
        if let Ok(bytes) = slice.get_mapped_range() {
            self.times.complete(
                bytemuck::cast_slice(&bytes),
                period,
                self.timer.encoder_writes,
            );
        }
        self.timer.readback.unmap();
    }
}

/// A submitted worker frame awaiting asynchronous readback. The Host can
/// freeze the pass identities before the originating Worlds are changed.
#[cfg(target_arch = "wasm32")]
pub struct BrowserTiming {
    sample: FrameSample,
    period: f32,
}

#[cfg(target_arch = "wasm32")]
impl BrowserTiming {
    pub(super) fn resolve(sample: FrameSample, gpu: &Graphics) -> Self {
        // Submit after the render work. WebGPU orders this copy on the same
        // queue and drives map_async on the worker's event loop.
        if sample.count > 0 {
            let mut copy = gpu.device.create_command_encoder(&Default::default());
            sample.resolve(&mut copy);
            gpu.queue.submit([copy.finish()]);
        }
        Self {
            sample,
            period: gpu.queue.get_timestamp_period(),
        }
    }

    /// Passes issued in this frame, in query order.
    pub fn passes(&self) -> impl Iterator<Item = GpuPass> + '_ {
        self.sample.times.passes.iter().map(|(scope, _)| *scope)
    }

    /// Passes omitted due to readback or query pool exhaustion.
    pub fn dropped_passes(&self) -> u64 {
        self.sample.times.dropped_passes
    }

    /// Return the slot to the pool only after the mapping has settled. This
    /// callback must not hold the Host or a stopped capture alive.
    pub fn read(self, done: impl FnOnce(GpuTimings) + 'static) {
        let Self {
            mut sample,
            period,
        } = self;
        if sample.count == 0 {
            done(sample.times);
            return;
        }
        let readback = sample.timer.readback.clone();
        readback
            .slice(..sample.bytes())
            .map_async(wgpu::MapMode::Read, move |result| {
                if result.is_ok() {
                    sample.collect(period);
                } else {
                    sample.timer.readback.unmap();
                }
                done(sample.times);
            });
    }
}

impl GpuTimings {
    fn complete(&mut self, ticks: &[u64], period: f32, encoder_writes: bool) {
        let pairs = if encoder_writes {
            // The first and last query surround every pass in the command buffer.
            self.frame = interval(&[ticks[0], ticks[ticks.len() - 1]], period);
            &ticks[1..ticks.len() - 1]
        } else {
            // Never report a partial envelope as a whole-frame measurement.
            if self.frame != GpuFrameTime::CapacityDropped {
                self.frame = interval(ticks, period);
            }
            ticks
        };
        for ((_, time), pair) in self.passes.iter_mut().zip(pairs.as_chunks::<2>().0) {
            *time = interval(pair, period);
        }
    }
}

fn interval(ticks: &[u64], period: f32) -> GpuFrameTime {
    let (intervals, tail) = ticks.as_chunks::<2>();
    if intervals.is_empty() || !tail.is_empty() || !period.is_finite() || period <= 0.0 {
        return GpuFrameTime::Unavailable;
    }

    // Stages of adjacent passes may overlap. The sum of individual durations
    // would count that overlap twice.
    let mut first = u64::MAX;
    let mut last = 0;
    for &[start, end] in intervals {
        if start == 0 || end == u64::MAX || end <= start {
            return GpuFrameTime::Disjoint;
        }
        first = first.min(start);
        last = last.max(end);
    }

    let ns = (last - first) as f64 * f64::from(period);
    if ns >= u64::MAX as f64 {
        return GpuFrameTime::Disjoint;
    }
    GpuFrameTime::Available(ns.round() as u64)
}

#[cfg(test)]
#[path = "gpu_timing_tests.rs"]
mod tests;
