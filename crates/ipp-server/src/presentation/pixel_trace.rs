//! Optional, bounded offscreen evidence for the native GUI latency benchmark.
//! Each record names an existing validated presentation. No additional frame
//! is requested and no clock or timing control crosses the client protocol.

use ipp_protocol::host::presentation::PresentedFrame;
use std::fs::File;
use std::io::Write;

const SIDE: u32 = 16;

/// The coordinate system and row order returned by an offscreen read.
#[derive(Clone, Copy)]
pub enum PixelOrigin {
    /// Metal and WebGPU use a top-left origin and top-to-bottom rows.
    TopLeft,
    /// GLES reads up from the bottom-left of the viewport.
    BottomLeft,
}

/// A local observer of validated Host presentations, independent of client captures.
pub struct PixelTrace {
    file: File,
    position: [u32; 2],
    remaining: usize,
}

impl PixelTrace {
    /// Enable one bounded trace for this offscreen Host only when a path is supplied.
    pub fn from_environment(window: bool) -> Result<Option<Self>, String> {
        let Some(path) = std::env::var_os("IPP_PIXEL_TRACE") else {
            return Ok(None);
        };

        if window {
            return Err("Pixel tracing requires an offscreen surface".into());
        }

        let position = std::env::var("IPP_PIXEL_ORIGIN").map_err(|e| e.to_string())?;
        let (x, y) = position
            .split_once(',')
            .ok_or("Expected top-left sample position x,y")?;
        let position = [
            x.parse().map_err(|_| "Invalid sample x")?,
            y.parse().map_err(|_| "Invalid sample y")?,
        ];

        Ok(Some(Self {
            file: File::create_new(path).map_err(|e| e.to_string())?,
            position,
            remaining: 65_536,
        }))
    }

    /// Called only from HostServices::observe_presentation after a successful draw
    /// and authority validation. A failed sample stops the trace, never the Host.
    pub fn observe<E>(
        &mut self,
        frame: &PresentedFrame,
        origin: PixelOrigin,
        read: impl FnOnce([u32; 2], [u32; 2], &mut [u8]) -> Result<(), E>,
    ) {
        let [x, y] = self.position;
        let viewport = frame.view.binding.viewport;
        if self.remaining == 0
            || viewport.width.saturating_sub(x) < SIDE
            || viewport.height.saturating_sub(y) < SIDE
        {
            return;
        }

        let y = match origin {
            PixelOrigin::TopLeft => y,
            PixelOrigin::BottomLeft => viewport.height - y - SIDE,
        };
        let mut bytes = [0u8; (SIDE * SIDE * 4) as usize];
        let submitted = timestamp();
        if read([x, y], [SIDE; 2], &mut bytes).is_err() {
            self.remaining = 0;
            return;
        }
        let ready = timestamp();

        // Hash top-to-bottom RGBA8 rows on every renderer, outside the timed read.
        let mut signature = 0x811c9dc5u32;
        let mut rows = bytes.as_chunks::<{ (SIDE * 4) as usize }>().0.iter();
        while let Some(row) = match origin {
            PixelOrigin::TopLeft => rows.next(),
            PixelOrigin::BottomLeft => rows.next_back(),
        } {
            for &byte in row {
                signature = (signature ^ u32::from(byte)).wrapping_mul(16_777_619);
            }
        }

        self.remaining -= 1;
        if writeln!(
            self.file,
            "{},{},{},{},{submitted},{ready},{signature}",
            frame.view.selection, frame.sequence, frame.publication.host, frame.publication.serial
        )
        .is_err()
        {
            self.remaining = 0;
        }
    }
}

// Use the same monotonic timebase as Node's process.hrtime.bigint on each platform.
#[cfg(target_os = "macos")]
fn timestamp() -> u64 {
    unsafe extern "C" {
        fn clock_gettime_nsec_np(clock: i32) -> u64;
    }
    const CLOCK_MONOTONIC_RAW: i32 = 4;
    // SAFETY: macOS accepts this clock id and returns a scalar without accessing caller memory.
    unsafe { clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW) }
}

#[cfg(target_os = "linux")]
fn timestamp() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: This valid clock writes a single timespec to exclusive stack storage synchronously.
    let status = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    assert_eq!(status, 0);
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

#[cfg(test)]
#[path = "pixel_trace_tests.rs"]
mod tests;
