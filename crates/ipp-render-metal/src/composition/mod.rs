//! Metal submission over immutable World outputs. Passes share only the current
//! frame's resources and the service's retained device state.

mod camera;
mod camera_images;
mod canvas;
mod mesh;
mod service;
mod shadows;
pub(crate) mod statistics;
mod surface;

pub use service::MetalRenderService;

use std::{collections::BTreeMap, fmt, rc::Rc};

use ipp_core::{
    HostRuntime, OutputRef, WorldPublicationId, WorldViewport,
    systems::render::plot_presentation::RenderEntity,
};
use ipp_render_scene::screen_damage::{CanvasSurfaceView, Repaint, ScreenDamage};
use ipp_render_scene::statistics::SurfaceCacheDiagnostic;

use crate::{
    canvas::CanvasScene,
    canvas_images::PaintImage,
    device::{Frame, Target},
    lighting::Lighting,
};

const BACKGROUND: [f32; 4] = [0.003095975, 0.004400849, 0.007194409, 1.0];
const IDENTITY: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// A scoped failure to configure or present a Metal output.
#[derive(Debug)]
pub enum MetalRenderError {
    /// The exact completed Canvas publication is unavailable or invalid.
    InvalidCanvas,
    /// The exact completed camera publication is unavailable or invalid.
    InvalidCamera,
    /// The requested extent cannot be presented as configured.
    InvalidViewport,
    /// A Metal allocation, encoding or command buffer failed.
    Device(String),
}

impl fmt::Display for MetalRenderError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCanvas => out.write_str("selected canvas publication is invalid"),
            Self::InvalidCamera => out.write_str("selected camera publication is invalid"),
            Self::InvalidViewport => out.write_str("invalid Metal viewport"),
            Self::Device(reason) => write!(out, "Metal: {reason}"),
        }
    }
}

impl std::error::Error for MetalRenderError {}

impl From<ipp_render_scene::lighting::InvalidCamera> for MetalRenderError {
    fn from(_: ipp_render_scene::lighting::InvalidCamera) -> Self {
        Self::InvalidCamera
    }
}

/// Completed draw statistics.
#[derive(Default)]
pub struct MetalFrameSummary {
    /// Per-frame glyph coverage and residency.
    pub glyphs: ipp_render_scene::glyph_images::GlyphStatistics,
    /// Submitted draw calls.
    pub draw_calls: u32,
    /// Submitted triangles.
    pub triangles: u32,
    /// Published draws whose resources or material path were unavailable.
    pub failed_draw_calls: u32,
    /// GPU execution duration of a measured draw without readback.
    #[cfg(feature = "instrumentation")]
    pub gpu_elapsed_ns: Option<u64>,
    /// Stage-boundary timings, in render encoder order.
    #[cfg(feature = "instrumentation")]
    pub gpu_passes: Vec<crate::MetalGpuPass>,
    /// Render encoders beyond the bounded hardware sample capacity.
    #[cfg(feature = "instrumentation")]
    pub gpu_dropped: u64,
}

impl MetalFrameSummary {
    pub(super) fn fail(&mut self) {
        self.failed_draw_calls = self.failed_draw_calls.saturating_add(1);
    }
}

/// Exact Host-selected source, dimensions and clock for one native presentation.
#[derive(Clone, Copy)]
pub struct MetalPresentation {
    /// Root Camera or Canvas output.
    pub output: OutputRef,
    /// Most recent completed World publication selected by the Host.
    pub publication: WorldPublicationId,
    /// Physical presentation viewport.
    pub viewport: WorldViewport,
    /// Host-owned presentation time in seconds.
    pub time: f64,
}

struct SurfaceView<'a> {
    projection: [f32; 16],
    camera: [f32; 16],
    lighting: &'a Lighting,
}

#[derive(Clone, Copy)]
struct OutputSource {
    output: OutputRef,
    publication: WorldPublicationId,
}

struct DrawResources<'a> {
    root: OutputRef,
    old_damage: Option<ScreenDamage<crate::canvas_batches::Recording>>,
    next_damage: Option<ScreenDamage<crate::canvas_batches::Recording>>,
    frame: &'a mut Frame,
    summary: &'a mut MetalFrameSummary,
    images: BTreeMap<ImageKey, PreparedImage>,
    surfaces: Vec<(RenderEntity, SurfaceCacheDiagnostic)>,
    fullscreen: Option<(OutputSource, [f64; 2])>,
    overlay: Option<PaintImage>,
    paint_pixels: u64,
    included: BTreeMap<OutputRef, WorldPublicationId>,
    viewport: [u32; 2],
    target_pixels: u64,
    cached_pixels: u64,
    time: f64,
}

type ImageKey = (OutputRef, [u64; 2]);

struct PreparedImage {
    target: Rc<Target>,
    included: BTreeMap<OutputRef, WorldPublicationId>,
}

struct RetainedImage {
    target: Rc<Target>,
    size: [u32; 2],
    frame: u64,
}

impl DrawResources<'_> {
    fn root_repaint(
        &mut self,
        host: &HostRuntime,
        scene: CanvasScene<'_>,
        view: Option<CanvasSurfaceView>,
    ) -> Option<Repaint> {
        let (damage, repaint) =
            ScreenDamage::prepare(self.old_damage.take(), host, scene, self.viewport, view)?;
        self.next_damage = Some(damage);
        if repaint.is_some() {
            self.summary.draw_calls += 1;
            self.summary.triangles += 1;
        }
        repaint
    }

    fn image_key(output: OutputRef, physical: [f64; 2]) -> ImageKey {
        (output, physical.map(f64::to_bits))
    }
}
