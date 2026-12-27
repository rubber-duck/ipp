//! Exact root configuration, surface selection and immutable completed capture stamps.

use crate::{contract::wire_manifest::*, references::OutputReference};
use ipp_core::WorldViewport;

/// Sources fit together with a complete frame/capture reply in one bounded message.
pub const MAX_PRESENTATION_SOURCES: usize = (crate::MAX_MESSAGE_BYTES - 1024) / 65;

/// Included content at or beyond the immutable Host-admission evaluation cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentedSource {
    /// Exact requested output lifetime.
    pub output: OutputReference,
    /// First evaluation eligible after request admission.
    pub minimum_tick: u64,
    /// Completed source, or an equivalent retained image of that source's content.
    pub publication: PresentationIdentity,
    /// Actual included source evaluation tick.
    pub tick: u64,
}

#[cfg(test)]
#[path = "presentation_tests.rs"]
mod tests;

/// Transport identity pair; never constructs a private core runtime token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentationIdentity {
    /// Runtime Host identity, never a durable World identity.
    pub host: u64,
    /// Monotonic generation or publication revision within that Host.
    pub serial: u64,
}

/// Configuration acknowledgement, not a successful render.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RootBinding {
    /// Exact selected producer lifetime.
    pub output: OutputReference,
    /// Acknowledged drawing and layout extent.
    pub viewport: WorldViewport,
    /// Fresh even on an equal-value explicit bind.
    pub generation: PresentationIdentity,
}

impl From<ipp_core::RootOutputBinding> for RootBinding {
    fn from(binding: ipp_core::RootOutputBinding) -> Self {
        let (host, serial) = binding.generation.identity();
        Self {
            output: binding.output.into(),
            viewport: binding.viewport,
            generation: PresentationIdentity {
                host,
                serial,
            },
        }
    }
}

/// One actual platform drawing surface and its current context lifetime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentationSurface {
    /// Actual platform surface identity.
    pub id: u64,
    /// Fresh context lifetime on loss/replacement.
    pub context: u64,
    /// Maximum supported physical width.
    pub max_width: u32,
    /// Maximum supported physical height.
    pub max_height: u32,
}

/// The surface's explicit selection; a new selection never reuses its serial.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresentationView {
    /// Exact physical context and negotiated device bounds.
    pub surface: PresentationSurface,
    /// Fresh for each explicit selection, including A-to-B-to-A cycles.
    pub selection: u64,
    /// Exact Host root configuration.
    pub binding: RootBinding,
}

/// Successful renderer completion. It does not assert OS compositor scanout.
#[derive(Clone, Debug, PartialEq)]
pub struct PresentedFrame {
    /// Physical selection validated at draw/readback completion.
    pub view: PresentationView,
    /// Actual successful draw count; independent of World evaluation.
    pub sequence: u64,
    /// Actual source publication, not a requested historical replay.
    pub publication: PresentationIdentity,
    /// Completed main-pass draw submissions.
    pub draw_calls: u32,
    /// Submitted triangles.
    pub triangles: u32,
    /// Skipped draw submissions; success does not claim complete resource readiness.
    pub failed_draw_calls: u32,
    /// Deduplicated requested output inclusion witnesses.
    pub sources: Vec<PresentedSource>,
}

/// Presentation failures are distinct from authoring/session failures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentationError {
    /// This platform has no rendering surface.
    Unsupported,
    /// The selected publication, surface or transfer is unavailable.
    Unavailable,
    /// A selection, context, root generation or producer lifetime changed.
    StaleView,
    /// The acknowledged extent cannot be drawn exactly.
    InvalidViewport,
    /// An exact publication is no longer the currently authorized draw source.
    ObsoletePublication,
    /// Bounded reliable completion or readback storage is exhausted.
    Capacity,
    /// No eligible completion before the monotonic Host deadline.
    Timeout,
    /// Renderer draw or readback failed; no successful frame is claimed.
    DrawFailed,
}

/// Readback requested for this waiter only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentationCapture {
    /// Observe completion without reading pixels.
    None,
    /// Return the actual display pixels.
    Display,
    /// Black out sensitive GUI fields before creating the bulk read.
    Protected,
}

/// Host-owned time and rendering; no request steps evaluation.
#[derive(Clone, Debug, PartialEq)]
pub enum PresentationRequest {
    /// Discover the actual current surface and device bounds.
    Surface,
    /// Configure one physical surface independently of authoring sessions.
    Select {
        /// Exact discovered surface context.
        surface: PresentationSurface,
        /// Exact current root configuration.
        binding: RootBinding,
    },
    /// Resize the selected view's root in one step: rebind the same output with
    /// `viewport` and select the new binding, so no draw sees nothing selected.
    Resize {
        /// Exact current selection; any other fails as stale.
        view: PresentationView,
        /// New drawing and layout extent, validated as a selection's.
        viewport: WorldViewport,
    },
    /// Compare-and-clear only this exact selection.
    Clear(PresentationView),
    /// Await a future actual draw, bounded by a monotonic Host deadline.
    Frame {
        /// Exact physical/root selection.
        view: PresentationView,
        /// Optional strict lower sequence bound, never simulation time.
        after_sequence: Option<u64>,
        /// Optional exact current source requirement; no replay authority.
        publication: Option<PresentationIdentity>,
        /// Reserve an immutable top-left RGBA8 CPU snapshot.
        capture: PresentationCapture,
        /// Observe post-admission completed content from these exact outputs.
        after_outputs: Vec<OutputReference>,
    },
    /// Cancel an outstanding request without changing Host configuration.
    CancelFrame {
        /// Original correlation on this connection.
        request: u64,
    },
}

/// Capture chunks refer to an immutable, already stamped CPU snapshot.
#[derive(Clone, Debug, PartialEq)]
pub enum PresentationResponse {
    /// Actual current platform surface/context.
    Surface(PresentationSurface),
    /// Selection acknowledgement, not render completion.
    View(PresentationView),
    /// Actual successful draw.
    Frame(PresentedFrame),
    /// Readback completed and stamped before the drawing buffer was reused.
    Capture {
        /// Immutable source stamp retained across later selection/context changes.
        frame: PresentedFrame,
        /// Connection-owned read/release identity.
        read: crate::bulk_read::BulkReadReference,
        /// Exact RGBA8 byte length.
        bytes: u64,
    },
    /// Cleanup completed; never implies a draw.
    Complete,
    /// Typed operation failure leaving other Worlds and sessions usable.
    Error(PresentationError),
}

wire_record! {
    pub(crate) viewport: WorldViewport {
        width: u32, height: u32, device_pixel_ratio: f64,
    }
}

wire_record! {
    pub(crate) presentation_identity: PresentationIdentity { host: u64, serial: u64 }
}

wire_record! {
    pub(crate) root_binding: RootBinding {
        output: output_reference, viewport: viewport, generation: presentation_identity,
    }
}

wire_record! {
    presentation_surface: PresentationSurface {
        id: u64, context: u64, max_width: u32, max_height: u32,
    }
}

wire_record! {
    pub(crate) presentation_view: PresentationView {
        surface: presentation_surface, selection: u64, binding: root_binding,
    }
}

wire_record! {
    presented_source: PresentedSource {
        output: output_reference, minimum_tick: u64, publication: presentation_identity, tick: u64,
    }
}

wire_record! {
    presented_frame: PresentedFrame {
        view: presentation_view,
        sequence: u64,
        publication: presentation_identity,
        draw_calls: u32,
        triangles: u32,
        failed_draw_calls: u32,
        sources: [list presented_source; MAX_PRESENTATION_SOURCES],
    }
}

wire_enum! {
    presentation_capture: PresentationCapture {
        PRESENTATION_CAPTURE_NONE => None;
        PRESENTATION_CAPTURE_DISPLAY => Display;
        PRESENTATION_CAPTURE_PROTECTED => Protected;
    }
    invalid "presentation capture mode";
}

wire_enum! {
    pub(crate) presentation_request: PresentationRequest {
        PRESENTATION_REQUEST_SURFACE => Surface;
        PRESENTATION_REQUEST_SELECT => Select { surface: presentation_surface, binding: root_binding };
        PRESENTATION_REQUEST_RESIZE => Resize { view: presentation_view, viewport: viewport };
        PRESENTATION_REQUEST_CLEAR => Clear(presentation_view);
        PRESENTATION_REQUEST_FRAME => Frame {
            view: presentation_view,
            after_sequence: [option u64],
            publication: [option presentation_identity],
            capture: presentation_capture,
            after_outputs: [list output_reference; MAX_PRESENTATION_SOURCES],
        };
        PRESENTATION_REQUEST_CANCEL_FRAME => CancelFrame { request: u64 };
    }
}

wire_enum! {
    pub(crate) presentation_response: PresentationResponse {
        PRESENTATION_RESPONSE_SURFACE => Surface(presentation_surface);
        PRESENTATION_RESPONSE_VIEW => View(presentation_view);
        PRESENTATION_RESPONSE_FRAME => Frame(presented_frame);
        PRESENTATION_RESPONSE_CAPTURE => Capture { frame: presented_frame, read: bulk_reference, bytes: u64 };
        PRESENTATION_RESPONSE_COMPLETE => Complete;
        PRESENTATION_RESPONSE_ERROR => Error(presentation_error);
    }
}

wire_enum! {
    presentation_error: PresentationError {
        PRESENTATION_ERROR_UNSUPPORTED => Unsupported;
        PRESENTATION_ERROR_UNAVAILABLE => Unavailable;
        PRESENTATION_ERROR_STALE_VIEW => StaleView;
        PRESENTATION_ERROR_INVALID_VIEWPORT => InvalidViewport;
        PRESENTATION_ERROR_OBSOLETE_PUBLICATION => ObsoletePublication;
        PRESENTATION_ERROR_CAPACITY => Capacity;
        PRESENTATION_ERROR_TIMEOUT => Timeout;
        PRESENTATION_ERROR_DRAW_FAILED => DrawFailed;
    }
}
