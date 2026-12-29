//! Bounded native WebSocket ingress. Each connection multiplexes Host requests and World
//! sessions; one Host thread owns every World and service.

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tungstenite::protocol::{CloseFrame, WebSocketConfig, frame::coding::CloseCode};
use tungstenite::{Error, Message};

use crate::services::NativeHostServices;
use async_channel::{Receiver, Sender, TryRecvError, TrySendError};
use ipp_host_session::services::task_scheduler::TaskHandle;
use ipp_host_session::{
    Host, HostConnectionMessage, HostServices, ReliableResponse, ResponseBytes, ResponseLease,
};
use std::collections::{BTreeMap, VecDeque};

/// Maximum simultaneous connections served by this small native host. Each connection may
/// open any number of World sessions.
///
/// Each connection owns an I/O task and its share of the Host's output budget; eight
/// covers a development client, tools and a few peers. A further connection is answered
/// with HTTP 503 and closed before the WebSocket handshake.
pub const MAX_CONNECTIONS: usize = 8;

/// Transport allocation limit: the protocol's complete application message budget.
pub const MAX_MESSAGE_BYTES: usize = ipp_protocol::MAX_MESSAGE_BYTES;

/// Socket bytes read per connection before yielding to peer I/O tasks.
///
/// A message can contain arbitrarily many empty continuation frames, so actual socket reads
/// are limited, not only completed messages, and decoding yields to peer tasks. 64 KiB is a
/// few TCP segments per pass; the next pass continues where this one stopped.
const READ_BUDGET_BYTES: usize = 64 * 1024;

/// Decoded messages an I/O task may hold for the Host thread, per connection.
///
/// The socket reads only while the Host admits the connection's input and this window has
/// room, so a throttled Host backs its sender up through TCP instead of failing it. This is
/// read-ahead, not admission: the Host still admits each message itself. Matching the Host's
/// request admission window ([`ipp_host_session::MAX_PENDING`]) lets one Host frame refill a
/// connection's whole window, and each frame's per-connection service allowance drains it.
const INGRESS_MESSAGES: usize = ipp_host_session::MAX_PENDING;

/// Replies and events handed to an I/O task and not yet written, per connection.
///
/// Their bytes stay charged to the Host's reliable-output account until the socket flushes
/// them, so this count bounds only the hand-off channel. Matching [`INGRESS_MESSAGES`] lets one
/// flush pass hand over the replies to a full window of requests.
const OUTPUT_MESSAGES: usize = INGRESS_MESSAGES;

/// Connection lifecycle events waiting for the Host thread: each connection task sends
/// at most one `Open` and one `Closed`, and tasks beyond this wait for the Host to drain.
const CONNECTION_EVENTS: usize = 2 * MAX_CONNECTIONS;

/// One coalesced Host notification and one reusable waiter per connection. The
/// transport always rechecks its bounded queues after waking; notification count
/// carries no information. Keeping the waker avoids allocating a channel event
/// listener whenever an otherwise unchanged frame delivers progress.
#[derive(Default)]
struct ConnectionWakeState {
    pending: bool,
    closed: bool,
    waker: Option<Waker>,
}

struct ConnectionWakeup(Arc<Mutex<ConnectionWakeState>>);

struct ConnectionWaiter(Arc<Mutex<ConnectionWakeState>>);

impl ConnectionWakeup {
    fn new() -> (Self, ConnectionWaiter) {
        let state = Arc::new(Mutex::new(ConnectionWakeState::default()));
        (Self(state.clone()), ConnectionWaiter(state))
    }

    fn notify(&self) {
        let waker = {
            let mut state = self.0.lock().unwrap();
            if state.pending || state.closed {
                return;
            }
            state.pending = true;
            state.waker.clone()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl Drop for ConnectionWakeup {
    fn drop(&mut self) {
        let waker = {
            let mut state = self.0.lock().unwrap();
            state.closed = true;
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl ConnectionWaiter {
    fn poll(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), &'static str>> {
        let mut state = self.0.lock().unwrap();
        if state.pending {
            state.pending = false;
            return Poll::Ready(Ok(()));
        }
        if state.closed {
            return Poll::Ready(Err("Host closed"));
        }
        if !state
            .waker
            .as_ref()
            .is_some_and(|waker| waker.will_wake(cx.waker()))
        {
            state.waker = Some(cx.waker().clone());
        }
        Poll::Pending
    }

    async fn wait(
        &mut self,
        stream: &async_io::Async<TcpStream>,
        readable: bool,
        blocked_since: Option<Instant>,
        timeout: Option<Instant>,
    ) -> Result<(), String> {
        futures_lite::future::or(
            async {
                if readable {
                    // A Host wake can win with no input. Drop this registration
                    // with the losing future so the next wait rearms the socket.
                    stream.readable().await.map_err(|error| error.to_string())
                } else if blocked_since.is_some() {
                    std::future::poll_fn(|cx| stream.poll_writable(cx))
                        .await
                        .map_err(|error| error.to_string())
                } else {
                    std::future::pending().await
                }
            },
            futures_lite::future::or(
                async {
                    std::future::poll_fn(|cx| self.poll(cx))
                        .await
                        .map_err(str::to_string)
                },
                async {
                    if let Some(timeout) = timeout {
                        async_io::Timer::at(timeout).await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                    Ok(())
                },
            ),
        )
        .await
    }
}

impl Drop for ConnectionWaiter {
    fn drop(&mut self) {
        let mut state = self.0.lock().unwrap();
        state.closed = true;
        // Release the task reference even if the Host still owns its sender.
        state.waker = None;
    }
}

#[derive(Debug)]
struct BudgetedStream {
    stream: async_io::Async<TcpStream>,
    waiting_write: bool,
    remaining: usize,
    written: u64,
}

impl BudgetedStream {
    fn new(stream: TcpStream) -> io::Result<Self> {
        stream.set_read_timeout(None)?;
        stream.set_write_timeout(None)?;
        Ok(Self {
            stream: async_io::Async::new(stream)?,
            waiting_write: false,
            // The HTTP upgrade has its own timeout and bounded async turns.
            remaining: READ_BUDGET_BYTES,
            written: 0,
        })
    }

    fn begin_iteration(&mut self) {
        self.remaining = READ_BUDGET_BYTES;
    }
}

impl Read for BudgetedStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            // Tungstenite retains partial headers, payloads and fragmented messages
            // across WouldBlock. Never report EOF or rebuild its decoder here.
            return Err(io::ErrorKind::WouldBlock.into());
        }

        let limit = buffer.len().min(self.remaining);
        self.waiting_write = false;
        let count = self.stream.get_ref().read(&mut buffer[..limit])?;
        self.remaining -= count;
        Ok(count)
    }
}

impl Write for BudgetedStream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.waiting_write = true;
        let count = self.stream.get_ref().write(buffer)?;
        self.written = self.written.saturating_add(count as u64);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.get_ref().flush()
    }
}

struct ConnectionGuard(Arc<AtomicUsize>);

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

enum HostConnectionEvent {
    Open {
        id: u64,
        replies: Sender<ResponseBytes>,
        notify: ConnectionWakeup,
        failures: Sender<String>,
        ingress: Receiver<HostConnectionMessage>,
        queued: Arc<AtomicUsize>,
        throttled: Arc<AtomicBool>,
        completed: Arc<AtomicU64>,
        released: Arc<AtomicBool>,
    },
    Closed {
        id: u64,
    },
}

struct HostConnectionOutput {
    sender: Sender<ResponseBytes>,
    notify: ConnectionWakeup,
    failures: Sender<String>,
    pending: Option<ReliableResponse>,
    inflight: VecDeque<ResponseLease>,
    sent_before_draw: usize,
    acknowledged: u64,
    completed: Arc<AtomicU64>,
    released: Arc<AtomicBool>,
    failed: bool,
    _transport_memory: ipp_core::services::reliable_output::ReliableOutputLease,
    ingress: Receiver<HostConnectionMessage>,
    queued: Arc<AtomicUsize>,
    throttled: Arc<AtomicBool>,
}

impl HostConnectionOutput {
    /// Queue one reliable response without waiting. A full socket retains
    /// its head response and lease until the next opportunity to flush.
    fn forward(&mut self, reply: ReliableResponse) -> Result<bool, ()> {
        debug_assert!(self.pending.is_none());
        let (bytes, lease) = reply.into_parts();
        match self.sender.try_send(bytes) {
            Ok(()) => {
                self.inflight.push_back(lease);
                self.notify.notify();
                Ok(true)
            }
            Err(error) => {
                let closed = matches!(error, TrySendError::Closed(_));
                self.pending = Some(ReliableResponse::from_parts(error.into_inner(), lease));
                if closed {
                    Err(())
                } else {
                    Ok(false)
                }
            }
        }
    }
}

// Shared production coordination used by the listener and transport test driver.
struct NativeConnectionHost<P: HostServices> {
    host: Host<P>,
    started: Instant,
    outputs: BTreeMap<u64, HostConnectionOutput>,
}

impl<P: HostServices> NativeConnectionHost<P> {
    fn new() -> Result<Self, String> {
        Ok(Self {
            host: Host::new()?,
            started: Instant::now(),
            outputs: BTreeMap::new(),
        })
    }

    fn receive(&mut self, event: HostConnectionEvent) {
        self.host.maintain_connections(self.started.elapsed());
        match event {
            HostConnectionEvent::Open {
                id,
                replies,
                notify,
                failures,
                ingress,
                queued,
                throttled,
                completed,
                released,
            } => match self.host.open_connection(id) {
                Ok(_) => {
                    let memory = match self
                        .host
                        .reserve_connection_output_bytes(id, 2 * (MAX_MESSAGE_BYTES + 1024) + 16384)
                    {
                        Ok(memory) => memory,
                        Err(error) => {
                            report_connection_failure(&failures, &error);
                            self.host.close_connection(id);
                            return;
                        }
                    };
                    self.outputs.insert(
                        id,
                        HostConnectionOutput {
                            sender: replies,
                            notify,
                            failures,
                            pending: None,
                            inflight: VecDeque::new(),
                            sent_before_draw: 0,
                            acknowledged: 0,
                            completed,
                            released,
                            failed: false,
                            _transport_memory: memory,
                            ingress,
                            queued,
                            throttled,
                        },
                    );
                }
                Err(error) => {
                    report_connection_failure(&failures, &error);
                }
            },
            HostConnectionEvent::Closed {
                id,
            } => {
                self.outputs.remove(&id);
                self.host.close_connection(id);
            }
        }
    }

    fn tick(&mut self, dt: f64) -> Result<(), String> {
        self.host.maintain_connections(self.started.elapsed());
        // Each sender owns a bounded ingress queue. Visit every connection with
        // the same service allowance, independent of a noisy peer's readiness.
        for (&id, output) in &mut self.outputs {
            if output.failed {
                continue;
            }
            let mut failure = None;
            for _ in 0..INGRESS_MESSAGES {
                let admit = self.host.connection_accepts_input(id);
                if output.throttled.swap(!admit, Ordering::AcqRel) != !admit {
                    output.notify.notify();
                }
                if !admit {
                    break;
                }
                let message = match output.ingress.try_recv() {
                    Ok(message) => message,
                    Err(_) => break,
                };
                output.queued.fetch_sub(1, Ordering::AcqRel);
                output.notify.notify();
                if let Err(error) = self.host.receive_connection_message(id, message) {
                    failure = Some(error);
                    break;
                }
            }
            if let Some(error) = failure {
                output.failed = true;
                output.pending = None;
                report_connection_failure(&output.failures, &error);
                output.notify.notify();
                self.host.close_connection(id);
            }
        }
        let outputs = &mut self.outputs;
        let failures = self
            .host
            .tick_worlds_with_input_output(dt, |id, responses| {
                let Some(output) = outputs.get_mut(&id) else {
                    return;
                };
                // Never bypass an older response waiting for socket capacity.
                if output.failed || output.pending.is_some() {
                    return;
                }

                for reply in responses.take(OUTPUT_MESSAGES - output.sent_before_draw) {
                    if !matches!(output.forward(reply), Ok(true)) {
                        // A blocked or closed socket is handled at the ordinary
                        // flush boundary, outside the Host's frame.
                        break;
                    }
                    output.sent_before_draw += 1;
                }
            })?;
        for (id, error) in failures {
            if let Some(output) = self.outputs.get_mut(&id) {
                output.failed = true;
                output.pending = None;
                report_connection_failure(&output.failures, &error);
                output.notify.notify();
            }
            self.host.close_connection(id);
        }
        Ok(())
    }

    fn presentation_retry_wait(&self, last_frame: Instant, now: Instant) -> Duration {
        // Count evaluation and output work against the retry interval. A slow
        // turn, including work for another World, already gave the GPU time.
        let budget = PRESENTATION_RETRY.saturating_sub(now.duration_since(last_frame));
        let wait = self
            .host
            .presentation_retry_wait(now.duration_since(self.started), budget);
        if !wait.is_zero()
            && self.outputs.values().any(|output| {
                !output.failed
                    && !output.throttled.load(Ordering::Acquire)
                    && !output.ingress.is_empty()
            })
        {
            return Duration::ZERO;
        }

        wait
    }

    fn flush(&mut self) {
        let mut closed = Vec::new();
        for (&id, output) in &mut self.outputs {
            let completed = output.completed.load(Ordering::Acquire);
            while output.acknowledged < completed {
                output
                    .inflight
                    .pop_front()
                    .expect("socket completion has retained lease");
                output.acknowledged += 1;
            }
            if output.failed {
                continue;
            }
            let sent = std::mem::take(&mut output.sent_before_draw);
            for _ in sent..OUTPUT_MESSAGES {
                let Some(bytes) = output
                    .pending
                    .take()
                    .or_else(|| self.host.take_connection_response(id))
                else {
                    break;
                };
                match output.forward(bytes) {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(()) => {
                        closed.push(id);
                        break;
                    }
                }
            }
        }
        for id in closed {
            if let Some(output) = self.outputs.get_mut(&id) {
                output.failed = true;
                output.pending = None;
            }
            self.host.close_connection(id);
        }
    }
}

impl<P: HostServices> Drop for NativeConnectionHost<P> {
    fn drop(&mut self) {
        for (&id, output) in &self.outputs {
            report_connection_failure(&output.failures, "Host closed");
            self.host.close_connection(id);
        }
        for output in self.outputs.values() {
            output.notify.notify();
        }
        self.host.shutdown_tasks();
        // Every cancelled transport drops its encoded output before Host leases.
        debug_assert!(
            self.outputs
                .values()
                .all(|output| output.released.load(Ordering::Acquire))
        );
    }
}

struct SocketOutputLifetime {
    released: Arc<AtomicBool>,
    events: Sender<HostConnectionEvent>,
    id: u64,
    host_thread: std::thread::Thread,
}

impl Drop for SocketOutputLifetime {
    fn drop(&mut self) {
        self.released.store(true, Ordering::Release);
        let _ = self.events.try_send(HostConnectionEvent::Closed {
            id: self.id,
        });
        self.host_thread.unpark();
    }
}

fn report_connection_failure(sender: &Sender<String>, error: &str) {
    let end = error.floor_char_boundary(2048);
    let _ = sender.try_send(error[..end].to_owned());
}

/// Host settings chosen at startup.
#[derive(Default)]
pub struct ServeOptions {
    /// Run frames as fast as work permits instead of the default 60 Hz cadence.
    /// Intended for throughput measurements; the Host still supplies real elapsed time.
    pub uncapped: bool,
    /// Filesystem data source registered under its literal prefix.
    pub file_access: Option<(String, std::path::PathBuf)>,
    /// Explicit HTTP source namespaces; registration grants no export authority.
    pub http_prefixes: Vec<String>,
    /// Soft target in bytes for completed assets kept after their last consumer;
    /// `None` keeps the Host default and 0 evicts on release.
    pub asset_cache_bytes: Option<usize>,
    /// Embedder-owned stop signal, observed on the Host thread between turns.
    pub shutdown: Option<Arc<std::sync::atomic::AtomicBool>>,
}

/// Serve world-scoped connections with one owner for all worlds and services.
/// I/O tasks perform transport I/O and decode World requests as they arrive,
/// in parallel with Host frames; the Host owns simulation clocks and all state.
pub fn serve(
    listener: TcpListener,
    options: ServeOptions,
    ready: impl FnOnce(std::net::SocketAddr) -> io::Result<()>,
) -> io::Result<()> {
    serve_with::<NativeHostServices>(listener, options, ready)
}

/// [`serve`] with platform services composed by an embedder, such as a test host
/// that presents through its own graphics context. `P` is initialized on the
/// calling thread, which then runs every Host frame and presentation.
pub fn serve_with<P: HostServices>(
    listener: TcpListener,
    options: ServeOptions,
    ready: impl FnOnce(std::net::SocketAddr) -> io::Result<()>,
) -> io::Result<()> {
    serve_with_services::<P>(listener, options, |address, _| ready(address))
}

/// As [`serve_with`], exposing the initialized platform services while
/// publishing readiness so the Host may connect a presentation observer.
pub fn serve_with_services<P: HostServices>(
    listener: TcpListener,
    options: ServeOptions,
    ready: impl FnOnce(std::net::SocketAddr, &mut P) -> io::Result<()>,
) -> io::Result<()> {
    let log_level = crate::diagnostics::level_from_env()?;
    if !listener.local_addr()?.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the PoC host requires a loopback listener",
        ));
    }
    let address = listener.local_addr()?;
    let listener = async_io::Async::new(listener)?;
    let active = Arc::new(AtomicUsize::new(0));
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let sessions = AtomicU64::new(u64::try_from(seed).map_err(io::Error::other)?);
    let (events, incoming) = async_channel::bounded(CONNECTION_EVENTS);
    let mut host = NativeConnectionHost::<P>::new().map_err(io::Error::other)?;
    if let Some((prefix, root)) = options.file_access {
        let source = crate::services::io::FileSystemIoSource::new(
            &prefix,
            root,
            false,
            host.host.task_schedulers().io(),
        )
        .map_err(io::Error::other)?;
        host.host
            .runtime_mut()
            .io_mut()
            .register(&prefix, source)
            .map_err(io::Error::other)?;
    }

    for prefix in options.http_prefixes {
        if !prefix.starts_with("http://") && !prefix.starts_with("https://") {
            return Err(io::Error::other(
                "HTTP source prefix requires http:// or https://",
            ));
        }
        let source = crate::services::io::HttpIoSource::new(host.host.task_schedulers().io())
            .map_err(io::Error::other)?;
        host.host
            .runtime_mut()
            .io_mut()
            .register(&prefix, source)
            .map_err(io::Error::other)?;
    }

    if let Some(bytes) = options.asset_cache_bytes {
        host.host
            .runtime_mut()
            .asset_resources_mut()
            .set_idle_resident_bytes_target(bytes);
    }
    crate::diagnostics::install(log_level, 0);
    let host_thread = std::thread::current();
    let wake_thread = host_thread.clone();
    host.host
        .set_task_wakeup(Arc::new(move || wake_thread.unpark()));
    let io = host.host.task_schedulers().io();
    let (accepted, accepted_connections) = async_channel::bounded(MAX_CONNECTIONS);
    let accept_thread = host_thread.clone();
    let accept_task: TaskHandle<io::Result<()>> = io.spawn(async move {
        loop {
            let stream = listener.accept().await?.0.into_inner()?;
            accepted
                .send(stream)
                .await
                .map_err(|_| io::Error::other("Host listener closed"))?;
            accept_thread.unpark();
        }
    });
    let mut connection_tasks: Vec<TaskHandle<()>> = Vec::new();
    ready(address, host.host.services_mut())?;
    let frame_interval = if options.uncapped {
        Duration::ZERO
    } else {
        FRAME_INTERVAL
    };
    let mut last_frame = Instant::now();
    let mut next_frame = last_frame + frame_interval;
    loop {
        if options
            .shutdown
            .as_ref()
            .is_some_and(|signal| signal.load(Ordering::Acquire))
        {
            return Ok(());
        }

        for _ in 0..MAX_CONNECTIONS {
            let mut stream = match accepted_connections.try_recv() {
                Ok(stream) => stream,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Closed) => return Err(io::Error::other("Host listener closed")),
            };
            if stream.set_nodelay(true).is_err() {
                continue;
            }
            if active
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                    (count < MAX_CONNECTIONS).then_some(count + 1)
                })
                .is_err()
            {
                // Rejection must not block the shared simulation owner.
                if stream.set_nonblocking(true).is_err() {
                    continue;
                }
                let _ = stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                continue;
            }
            let guard = ConnectionGuard(Arc::clone(&active));
            let session_id = sessions
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |id| id.checked_add(1))
                .map_err(|_| io::Error::other("session identity space exhausted"))?;
            let events = events.clone();
            let thread = host_thread.clone();
            let wake_on_progress = !options.uncapped;
            connection_tasks.push(io.spawn(async move {
                let _guard = guard;
                if let Err(error) =
                    connection(stream, session_id, &events, thread, wake_on_progress).await
                {
                    crate::diagnostics::install(log_level, session_id);
                    diagnostic!(
                        Error,
                        "[IPP server] session.failed session={} reason={}",
                        session_id,
                        error
                    );
                }
            }));
        }

        for _ in 0..CONNECTION_EVENTS {
            let event = match incoming.try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Closed) => {
                    return Err(io::Error::other("Host ingress closed"));
                }
            };
            host.receive(event);
        }

        connection_tasks.retain(|task| !task.is_finished());
        if accept_task.is_finished() {
            return Err(io::Error::other("Host listener stopped"));
        }
        host.host.progress_resources().map_err(io::Error::other)?;
        let now = Instant::now();
        let frame_due = now >= next_frame;
        if frame_due {
            let dt = now.duration_since(last_frame).as_secs_f64().min(0.25);
            last_frame = now;
            host.tick(dt).map_err(io::Error::other)?;
        }
        host.flush();
        let finished = Instant::now();
        if frame_due {
            next_frame = advance_frame_deadline(next_frame, finished, frame_interval);
        }
        if !frame_interval.is_zero() {
            std::thread::park_timeout(next_frame.saturating_duration_since(Instant::now()));
        } else if accepted_connections.is_empty() && incoming.is_empty() {
            let wait = host.presentation_retry_wait(last_frame, finished);
            if !wait.is_zero() {
                // Ingress, reliable replies and Host tasks all unpark this
                // thread. A wake between inspection and park leaves a token.
                std::thread::park_timeout(wait);
            }
        }
    }
}

async fn connection(
    stream: TcpStream,
    session_id: u64,
    events: &Sender<HostConnectionEvent>,
    host_thread: std::thread::Thread,
    wake_on_progress: bool,
) -> Result<(), String> {
    let released = Arc::new(AtomicBool::new(false));
    let _output_lifetime = SocketOutputLifetime {
        released: released.clone(),
        events: events.clone(),
        id: session_id,
        host_thread: host_thread.clone(),
    };
    let config = WebSocketConfig::default()
        .read_buffer_size(16 * 1024)
        .write_buffer_size(0)
        .max_write_buffer_size(MAX_MESSAGE_BYTES + 1024)
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES));
    let handshake_deadline = Instant::now() + Duration::from_secs(10);
    let mut upgrade = tungstenite::accept_with_config(
        BudgetedStream::new(stream).map_err(|error| error.to_string())?,
        Some(config),
    );
    let mut socket = loop {
        match upgrade {
            Ok(socket) => break socket,
            Err(tungstenite::HandshakeError::Failure(error)) => return Err(error.to_string()),
            Err(tungstenite::HandshakeError::Interrupted(mut pending)) => {
                let stream = pending.get_ref().get_ref();
                if stream.remaining == 0 {
                    futures_lite::future::yield_now().await;
                } else {
                    wait_socket(stream, handshake_deadline).await?;
                }
                pending.get_mut().get_mut().begin_iteration();
                upgrade = pending.handshake();
            }
        }
    };

    let (replies, responses): (_, Receiver<ResponseBytes>) =
        async_channel::bounded(OUTPUT_MESSAGES);
    let (notify, mut notified) = ConnectionWakeup::new();
    let (failures, failure) = async_channel::bounded(1);
    let (input, ingress) = async_channel::bounded(INGRESS_MESSAGES);
    let queued = Arc::new(AtomicUsize::new(0));
    let throttled = Arc::new(AtomicBool::new(false));
    let completed = Arc::new(AtomicU64::new(0));
    let mut submitted = 0u64;
    events
        .send(HostConnectionEvent::Open {
            id: session_id,
            replies,
            notify,
            failures,
            ingress,
            queued: queued.clone(),
            throttled: throttled.clone(),
            completed: completed.clone(),
            released,
        })
        .await
        .map_err(|_| "Host is closed")?;
    host_thread.unpark();
    // Keep the shared backing allocation while each inline progress payload is sent.
    let mut progress_bytes = tungstenite::Bytes::from(Vec::with_capacity(128))
        .try_into_mut()
        .expect("unique progress storage");
    progress_bytes.reserve(128);
    let mut ready = false;
    let connected_at = Instant::now();
    let mut blocked_since = None;

    loop {
        // Terminal failure has independent reserved delivery, even when reliable
        // data fills the output channel or the socket cannot flush it.
        if let Ok(error) = failure.try_recv() {
            let congestion = error.contains("congestion");
            let _ = socket.close(Some(CloseFrame {
                code: if congestion {
                    CloseCode::Again
                } else {
                    CloseCode::Protocol
                },
                reason: if congestion {
                    "connection congestion"
                } else {
                    "invalid IPP request"
                }
                .into(),
            }));
            return Err(error);
        }
        // Reset only when the host regains control, not between socket.read calls.
        // The decoder may also consume its bounded buffer from the previous turn.
        socket.get_mut().begin_iteration();
        // Bound ingress work so a continuously readable peer cannot starve frames. While the
        // Host throttles this connection or the read-ahead window is full, unread messages
        // wait in the socket: the sender sees TCP backpressure, never a failure.
        for _ in 0..INGRESS_MESSAGES {
            if queued.load(Ordering::Acquire) >= INGRESS_MESSAGES
                || throttled.load(Ordering::Acquire)
                || blocked_since.is_some()
            {
                break;
            }
            match socket.read() {
                Ok(Message::Binary(bytes)) => {
                    queued.fetch_add(1, Ordering::AcqRel);
                    // Decoding needs no Host state; the encoding is released here.
                    let message = HostConnectionMessage::decode(bytes.to_vec());
                    if input.try_send(message).is_err() {
                        queued.fetch_sub(1, Ordering::AcqRel);
                        return Err("connection ingress closed".into());
                    }
                    host_thread.unpark();
                    futures_lite::future::yield_now().await;
                }
                Ok(Message::Close(_)) => return finish_close(&mut socket).await,
                Ok(Message::Ping(_) | Message::Pong(_)) => {}
                Ok(Message::Text(_)) => {
                    let _ = socket.close(Some(CloseFrame {
                        code: CloseCode::Unsupported,
                        reason: "binary IPP messages required".into(),
                    }));
                    return Err("text message rejected".into());
                }
                Ok(Message::Frame(_)) => return Err("unexpected raw frame".into()),
                Err(Error::ConnectionClosed | Error::AlreadyClosed) => return Ok(()),
                Err(Error::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => return Err(error.to_string()),
            }
        }

        let now = Instant::now();
        if !ready && now.duration_since(connected_at) >= Duration::from_secs(10) {
            return Err("IPP hello timed out".into());
        }

        let before_write = socket.get_ref().written;
        let flushed = match socket.flush() {
            Ok(()) => true,
            Err(Error::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => false,
            Err(Error::ConnectionClosed | Error::AlreadyClosed) => return Ok(()),
            Err(error) => return Err(error.to_string()),
        };
        if flushed {
            // Avoid waking the uncapped loop for an empty flush. A blocked
            // socket that recovered must release its Host leases promptly.
            if wake_on_progress || blocked_since.is_some() {
                completed.store(submitted, Ordering::Release);
                host_thread.unpark();
            }
            blocked_since = None;
            for _ in 0..OUTPUT_MESSAGES {
                let reply = match responses.try_recv() {
                    Ok(reply) => reply,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Closed) => return Err("Host closed the session".into()),
                };
                ready = true;
                submitted = submitted
                    .checked_add(1)
                    .ok_or("socket delivery identity exhausted")?;
                // Each evaluation produces another supersedable progress
                // message. Waking an uncapped Host on its own progress would
                // turn a full GPU queue into a continuous retry loop. The
                // next turn reclaims its one lease within the retry budget.
                let wake = wake_on_progress || !matches!(reply, ResponseBytes::Frame(_));
                let bytes = match reply {
                    ResponseBytes::Owned(bytes) => bytes.into(),
                    ResponseBytes::Frame(bytes) => {
                        // Only one physical-connection progress lease may be outstanding.
                        // A preceding send has released its Bytes before another is admitted.
                        progress_bytes.reserve(bytes.len());
                        progress_bytes.extend_from_slice(&bytes);
                        progress_bytes.split().freeze()
                    }
                };
                match socket.send(Message::Binary(bytes)) {
                    Ok(()) => {
                        completed.store(submitted, Ordering::Release);
                        if wake {
                            host_thread.unpark();
                        }
                    }
                    // This frame is already retained by Tungstenite: do not resend.
                    Err(Error::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {
                        blocked_since = Some(Instant::now());
                        break;
                    }
                    Err(Error::ConnectionClosed | Error::AlreadyClosed) => return Ok(()),
                    Err(error) => return Err(error.to_string()),
                }
            }
        } else {
            if socket.get_ref().written > before_write {
                blocked_since = Some(now);
            }
            let since = blocked_since.get_or_insert(now);
            if now.duration_since(*since) >= Duration::from_secs(30) {
                let _ = socket.close(Some(CloseFrame {
                    code: CloseCode::Again,
                    reason: "connection congestion".into(),
                }));
                return Err("connection congestion: no delivery progress for 30 seconds".into());
            }
        }

        let readable = queued.load(Ordering::Acquire) < INGRESS_MESSAGES
            && !throttled.load(Ordering::Acquire)
            && blocked_since.is_none();
        if readable && socket.get_ref().remaining == 0 {
            futures_lite::future::yield_now().await;
            continue;
        }
        let timeout = if !ready {
            Some(connected_at + Duration::from_secs(10))
        } else {
            // No periodic connection polling: only readiness and Host notifications.
            blocked_since.map(|since| since + Duration::from_secs(30))
        };
        notified
            .wait(&socket.get_ref().stream, readable, blocked_since, timeout)
            .await?;
    }
}

async fn wait_socket(stream: &BudgetedStream, deadline: Instant) -> Result<(), String> {
    futures_lite::future::or(
        async {
            if stream.waiting_write {
                stream.stream.writable().await
            } else {
                stream.stream.readable().await
            }
            .map_err(|error| error.to_string())
        },
        async {
            async_io::Timer::at(deadline).await;
            Err("WebSocket I/O timed out".into())
        },
    )
    .await
}

const FRAME_INTERVAL: Duration = Duration::from_nanos(16_666_667);
/// Maximum uncapped retry interval when the selected device is full.
const PRESENTATION_RETRY: Duration = Duration::from_micros(100);
#[cfg(test)]
const IO_POLL_INTERVAL: Duration = Duration::from_millis(2);

/// Keep the selected cadence across wakeup jitter and frame work. On an overrun
/// or with a zero interval, continue immediately without a missed-frame backlog.
fn advance_frame_deadline(deadline: Instant, now: Instant, interval: Duration) -> Instant {
    (deadline + interval).max(now)
}

async fn finish_close(socket: &mut tungstenite::WebSocket<BudgetedStream>) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match socket.flush() {
            Ok(()) | Err(Error::ConnectionClosed | Error::AlreadyClosed) => return Ok(()),
            Err(Error::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err("WebSocket close timed out".into());
                }
                wait_socket(socket.get_ref(), deadline).await?;
            }
            Err(error) => return Err(error.to_string()),
        }
    }
}

#[cfg(test)]
#[path = "websocket_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "websocket_congestion_tests.rs"]
mod congestion_tests;
