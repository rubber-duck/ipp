//! Loopback channel for renderer statistics and testing controls. Frames and
//! pixels use the common Host protocol.

use std::io;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError};
use std::time::Duration;

use tungstenite::{Error, Message, WebSocket};

/// Bound variable-length native source registration and input requests.
const MAX_REQUEST_BYTES: usize = 8192;

/// Idle wait between socket reads, which bounds output latency.
const POLL_INTERVAL: Duration = Duration::from_millis(1);

/// Whether this build honours [`PresentationTesting`] controls.
const INSTRUMENTATION: bool = cfg!(feature = "instrumentation");

/// A decoded client request, applied by the Host at its next frame.
#[derive(Debug, PartialEq)]
pub enum PresentationControl {
    /// Bounded native HTML bridge message.
    NativeHtml {
        /// Presentation connection generation.
        connection: u64,
        /// Request identifier scoped to the connection.
        id: u32,
        /// Request payload.
        bytes: Vec<u8>,
    },
    /// The previous presentation client disconnected.
    Disconnect,
    /// Ask the window Host to stop.
    Shutdown,
    /// Platform event batch for the current client.
    WindowEvents {
        /// Presentation connection generation.
        connection: u64,
        /// Request identifier scoped to the connection.
        id: u32,
    },
    /// Update the text owner and caret on a native window.
    WindowText {
        /// Native text ownership token.
        token: u32,
        /// Normalized caret rectangle.
        caret: [f64; 4],
    },
    /// Inject a native window event in an instrumented build.
    WindowTest {
        /// Platform test event kind.
        kind: u8,
        /// Horizontal coordinate.
        x: f32,
        /// Vertical coordinate.
        y: f32,
    },
    /// Snapshot of the completed presentation.
    Statistics {
        /// Presentation connection generation.
        connection: u64,
        /// Request identifier scoped to the connection.
        id: u32,
    },
    /// An instrumentation-only control.
    Testing(PresentationTesting),
}

/// Controls of `@ipp/client/testing`; only an `instrumentation` build applies them.
#[derive(Debug, PartialEq)]
#[cfg_attr(not(feature = "instrumentation"), allow(dead_code))]
pub enum PresentationTesting {
    /// Override the limits of a raster glyph atlas.
    GlyphAtlasLimits {
        /// Maximum resident atlas pages.
        max_pages: u32,
        /// Number of unused frames before retirement.
        idle_page_frames: u32,
    },
    /// Limit optional cached images.
    SurfaceCacheBudget {
        /// Maximum resident image bytes.
        bytes: u32,
    },
    /// Check GL errors after individual draws.
    ExhaustiveDrawChecks {
        /// Whether to check each draw.
        enabled: bool,
    },
    /// Suspend the presenting context.
    ContextLoss,
    /// Recover the presenting context.
    ContextRestore,
}

/// A Host message for the connected client.
pub enum PresentationOutput {
    /// Bounded native HTML bridge message.
    NativeHtml {
        /// Presentation connection generation.
        connection: u64,
        /// Request identifier scoped to the connection.
        id: u32,
        /// Encoded reply or presentation error.
        result: Result<Vec<u8>, String>,
    },
    /// Platform event batch for the current client.
    WindowEvents {
        /// Presentation connection generation.
        connection: u64,
        /// Request identifier scoped to the connection.
        id: u32,
        /// Length-prefixed platform event payload.
        events: Vec<u8>,
    },
    /// Maximum dimensions of the drawing buffer.
    ViewportLimits {
        /// Maximum width in pixels.
        max_width: u32,
        /// Maximum height in pixels.
        max_height: u32,
    },
    /// Snapshot of the completed presentation.
    Statistics {
        /// Presentation connection generation.
        connection: u64,
        /// Request identifier scoped to the connection.
        id: u32,
        /// Serialized renderer observations.
        snapshot: String,
    },
    /// A request this build cannot honour; the client fails its connection.
    Failure(String),
}

pub(super) fn decode(bytes: &[u8]) -> Result<PresentationControl, String> {
    let u32_at = |offset: usize| -> Result<u32, String> {
        bytes
            .get(offset..offset + 4)
            .map(|word| u32::from_le_bytes(word.try_into().expect("four bytes")))
            .ok_or_else(|| "truncated presentation request".to_owned())
    };
    let flag_at = |offset: usize| match bytes.get(offset) {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err("invalid diagnostics flag".to_owned()),
    };

    let (control, length) = match bytes.first() {
        Some(14) if bytes.len() == 37 => {
            let mut caret = [0.0; 4];
            for (value, word) in caret.iter_mut().zip(bytes[5..].as_chunks::<8>().0) {
                *value = f64::from_le_bytes(*word);
            }

            if !caret.iter().all(|n| n.is_finite()) || caret[2] < 0.0 || caret[3] < 0.0 {
                return Err("invalid window caret".into());
            }

            // Carets may move outside clipped text. Keep the candidate panel
            // on the content area and avoid overflow scaling into screen points.
            for value in &mut caret {
                *value = value.clamp(0.0, 1.0);
            }

            (
                PresentationControl::WindowText {
                    token: u32_at(1)?,
                    caret,
                },
                37,
            )
        }
        Some(13) => (PresentationControl::Shutdown, 1),
        Some(12) if (10..=MAX_REQUEST_BYTES).contains(&bytes.len()) => (
            PresentationControl::NativeHtml {
                connection: 0,
                id: u32_at(1)?,
                bytes: bytes[5..].to_vec(),
            },
            bytes.len(),
        ),
        Some(10) => (
            PresentationControl::WindowEvents {
                connection: 0,
                id: u32_at(1)?,
            },
            5,
        ),
        Some(11) => {
            let kind = *bytes.get(1).ok_or("truncated window test")?;
            let x = f32::from_bits(u32_at(2)?);
            let y = f32::from_bits(u32_at(6)?);
            if !x.is_finite()
                || !y.is_finite()
                || !matches!(kind, 1..=3 | 5..=12)
                || (kind == 8 && (!(400.0..=1024.0).contains(&x) || !(300.0..=1024.0).contains(&y)))
                || (matches!(kind, 1..=3)
                    && (!(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y)))
            {
                return Err("invalid window test event".into());
            }
            (
                PresentationControl::WindowTest {
                    kind,
                    x,
                    y,
                },
                10,
            )
        }
        Some(9) => (
            PresentationControl::Statistics {
                connection: 0,
                id: u32_at(1)?,
            },
            5,
        ),
        Some(4) => (
            PresentationControl::Testing(PresentationTesting::GlyphAtlasLimits {
                max_pages: u32_at(1)?,
                idle_page_frames: u32_at(5)?,
            }),
            9,
        ),
        Some(5) => (
            PresentationControl::Testing(PresentationTesting::SurfaceCacheBudget {
                bytes: u32_at(1)?,
            }),
            5,
        ),
        Some(6) => (
            PresentationControl::Testing(PresentationTesting::ExhaustiveDrawChecks {
                enabled: flag_at(1)?,
            }),
            2,
        ),
        Some(7) => (
            PresentationControl::Testing(PresentationTesting::ContextLoss),
            1,
        ),
        Some(8) => (
            PresentationControl::Testing(PresentationTesting::ContextRestore),
            1,
        ),
        _ => return Err("unknown presentation request".to_owned()),
    };
    if bytes.len() != length {
        return Err("presentation request has trailing bytes".to_owned());
    }

    Ok(control)
}

pub(super) fn encode(output: PresentationOutput) -> Vec<u8> {
    match output {
        PresentationOutput::NativeHtml {
            id,
            result,
            ..
        } => {
            let mut bytes = vec![7];
            bytes.extend_from_slice(&id.to_le_bytes());
            bytes.push(u8::from(result.is_err()));
            bytes.extend(result.unwrap_or_else(String::into_bytes));
            bytes
        }
        PresentationOutput::WindowEvents {
            id,
            events,
            ..
        } => {
            let mut bytes = vec![6];
            bytes.extend_from_slice(&id.to_le_bytes());
            bytes.extend(events);
            bytes
        }
        PresentationOutput::ViewportLimits {
            max_width,
            max_height,
        } => [
            &[1][..],
            &max_width.to_le_bytes(),
            &max_height.to_le_bytes(),
        ]
        .concat(),
        PresentationOutput::Statistics {
            id,
            snapshot,
            ..
        } => [&[5][..], &id.to_le_bytes(), snapshot.as_bytes()].concat(),
        PresentationOutput::Failure(message) => [&[4][..], message.as_bytes()].concat(),
    }
}

/// Bound pending requests. Backpressure only blocks the socket thread.
pub const CONTROL_CAPACITY: usize = 64;

/// Serve presentation clients on a dedicated thread until the Host exits.
pub fn spawn(
    listener: TcpListener,
    control: SyncSender<PresentationControl>,
    output: Receiver<PresentationOutput>,
) -> io::Result<()> {
    if !listener.local_addr()?.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "presentation requires loopback",
        ));
    }
    listener.set_nonblocking(true)?;
    std::thread::Builder::new()
        .name("ipp-presentation".into())
        .spawn(move || serve(&listener, &control, &output))?;
    Ok(())
}

fn serve(
    listener: &TcpListener,
    control: &SyncSender<PresentationControl>,
    output: &Receiver<PresentationOutput>,
) {
    // Limits are reported when they change; a later client receives the latest.
    let mut limits = None;
    let mut connection = 0u64;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                let Some(next) = connection.checked_add(1) else {
                    return;
                };
                connection = next;
                if let Err(error) = client(stream, control, output, &mut limits, connection) {
                    eprintln!("Host presentation client failed: {error}");
                }
                let _ = control.send(PresentationControl::Disconnect);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                // Without a client, keep only the latest limits.
                loop {
                    match output.try_recv() {
                        Ok(
                            message @ PresentationOutput::ViewportLimits {
                                ..
                            },
                        ) => limits = Some(encode(message)),
                        Ok(_) => {}
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => return,
                    }
                }
                std::thread::sleep(POLL_INTERVAL);
            }
            Err(error) => {
                eprintln!("Host presentation listener failed: {error}");
                return;
            }
        }
    }
}

fn client(
    stream: TcpStream,
    control: &SyncSender<PresentationControl>,
    output: &Receiver<PresentationOutput>,
    limits: &mut Option<Vec<u8>>,
    connection: u64,
) -> Result<(), String> {
    stream
        .set_nonblocking(false)
        .and_then(|()| stream.set_write_timeout(Some(Duration::from_secs(10))))
        .and_then(|()| stream.set_read_timeout(Some(Duration::from_secs(10))))
        .map_err(|error| error.to_string())?;
    let config = tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(MAX_REQUEST_BYTES))
        .max_frame_size(Some(MAX_REQUEST_BYTES));
    let mut socket =
        tungstenite::accept_with_config(stream, Some(config)).map_err(|error| error.to_string())?;
    // Short reads let one thread alternate between requests and output.
    socket
        .get_ref()
        .set_read_timeout(Some(POLL_INTERVAL))
        .map_err(|error| error.to_string())?;
    // The build configuration comes first, so the client knows before any
    // call whether this host honours testing controls.
    send(&mut socket, vec![2, u8::from(INSTRUMENTATION)])?;
    if let Some(bytes) = limits.clone() {
        send(&mut socket, bytes)?;
    }

    loop {
        match socket.read() {
            Ok(Message::Binary(bytes)) => {
                if bytes.len() > MAX_REQUEST_BYTES {
                    return Err("oversized presentation request".into());
                }
                let mut request = decode(&bytes)?;
                if let PresentationControl::NativeHtml {
                    connection: owner,
                    ..
                }
                | PresentationControl::Statistics {
                    connection: owner,
                    ..
                }
                | PresentationControl::WindowEvents {
                    connection: owner,
                    ..
                } = &mut request
                {
                    *owner = connection;
                }
                control
                    .send(request)
                    .map_err(|_| "the Host stopped".to_owned())?;
            }
            Ok(Message::Close(_)) | Err(Error::ConnectionClosed | Error::AlreadyClosed) => {
                return Ok(());
            }
            Ok(Message::Ping(_) | Message::Pong(_)) => {}
            Ok(Message::Text(_) | Message::Frame(_)) => {
                return Err("binary presentation requests required".into());
            }
            Err(Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(error) => return Err(error.to_string()),
        }

        loop {
            match output.try_recv() {
                Ok(message) => {
                    if matches!(
                        &message,
                        PresentationOutput::NativeHtml { connection: owner, .. }
                            | PresentationOutput::Statistics {connection: owner, ..}
                            | PresentationOutput::WindowEvents { connection: owner, .. }
                            if *owner != connection
                    ) {
                        continue;
                    }
                    let limit = matches!(message, PresentationOutput::ViewportLimits { .. });
                    let bytes = encode(message);
                    if limit {
                        *limits = Some(bytes.clone());
                    }
                    send(&mut socket, bytes)?;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
    }
}

fn send(socket: &mut WebSocket<TcpStream>, bytes: Vec<u8>) -> Result<(), String> {
    socket
        .send(Message::Binary(bytes.into()))
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_text_owner_and_caret_are_one_bounded_request() {
        let mut bytes = vec![14];
        bytes.extend_from_slice(&0x1234_5678u32.to_le_bytes());
        for value in [-0.5f64, 0.25, 0.0, 0.1] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }

        assert_eq!(
            decode(&bytes),
            Ok(PresentationControl::WindowText {
                token: 0x1234_5678,
                caret: [0.0, 0.25, 0.0, 0.1],
            })
        );
        assert!(decode(&bytes[..36]).is_err());
        bytes[29..].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(decode(&bytes).is_err());
        bytes[29..].copy_from_slice(&(-1.0f64).to_le_bytes());
        assert!(decode(&bytes).is_err());
    }
}
