//! Native presentation observations. Captures and frame fences remain on the Host connection.

pub mod channel;
pub mod native_html;
mod observer;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod pixel_trace;
pub mod statistics;

pub use observer::PresentationObserver;
