//! The native offscreen Hosts answer renderer observations on the Host thread.

use std::{
    io,
    net::{IpAddr, SocketAddr, TcpListener},
    sync::mpsc::{self, Receiver, Sender},
};

use ipp_core::{
    HostFrameReport, HostRuntime, WorldId,
    systems::render::statistics::{RenderStatistics, SurfaceCacheDiagnostic},
};

use super::{
    channel::{self, PresentationControl, PresentationOutput, PresentationTesting},
    native_html::NativeHtmlCommand,
    statistics::{self, DeviceInfo, StatisticsTotals},
};

struct Client {
    requests: Receiver<PresentationControl>,
    output: Sender<PresentationOutput>,
    api: &'static str,
    renderer: String,
}

/// A presentation endpoint lives with its Host, including periods without a client.
#[derive(Default)]
pub struct PresentationObserver {
    client: Option<Client>,
    world: Option<WorldId>,
    totals: StatisticsTotals,
    lost: bool,
}

/// Controls received at the Host service boundary. Only instrumented builds apply them.
#[derive(Default)]
pub struct PresentationActions {
    /// Recreate the suspended graphics context.
    pub restore: bool,
    /// Optional image budget in bytes.
    pub cache_budget: Option<usize>,
}

impl PresentationObserver {
    /// Start a loopback companion for this renderer before announcing Host readiness.
    pub fn listen(
        &mut self,
        ip: IpAddr,
        api: &'static str,
        renderer: String,
        limit: u32,
    ) -> io::Result<SocketAddr> {
        let listener = TcpListener::bind((ip, 0))?;
        let address = listener.local_addr()?;
        let (control, requests) = mpsc::sync_channel(channel::CONTROL_CAPACITY);
        let (output, responses) = mpsc::channel();
        output
            .send(PresentationOutput::ViewportLimits {
                max_width: limit,
                max_height: limit,
            })
            .map_err(io::Error::other)?;
        channel::spawn(listener, control, responses)?;
        self.client = Some(Client {
            requests,
            output,
            api,
            renderer,
        });
        Ok(address)
    }

    /// Keep the same whole-Host layout totals as the GLES presenter.
    pub fn record_frame(&mut self, host: &mut HostRuntime, frame: &HostFrameReport) {
        self.totals.record_frame(host, frame);
    }

    /// Accumulate once, after successful presentation, independently of client polling.
    pub fn presented(&mut self, world: WorldId, statistics: &RenderStatistics) {
        self.world = Some(world);
        self.totals.accumulate(statistics);
    }

    /// A recovered device must not answer with the previous context's cache state.
    pub fn invalidate(&mut self) {
        self.world = None;
    }

    /// Whether a simulated context loss is preventing submission.
    pub fn active(&self) -> bool {
        !self.lost
    }

    /// Answer requests from a stable point between draws. Only collect variable-size
    /// observations when requested and never block the frame on a socket write.
    pub fn service(
        &mut self,
        statistics: &RenderStatistics,
        readback_ms: f64,
        surfaces: impl FnMut(WorldId, &mut Vec<SurfaceCacheDiagnostic>),
    ) -> PresentationActions {
        self.service_with_html(statistics, readback_ms, surfaces, |_| {
            Err("Native HTML input unavailable".into())
        })
    }

    /// The browser adapter receives requests and disconnects in socket order.
    pub fn service_with_html(
        &mut self,
        statistics: &RenderStatistics,
        readback_ms: f64,
        mut surfaces: impl FnMut(WorldId, &mut Vec<SurfaceCacheDiagnostic>),
        mut html: impl FnMut(NativeHtmlCommand<'_>) -> Result<Vec<u8>, String>,
    ) -> PresentationActions {
        let mut actions = PresentationActions::default();
        let Some(client) = &self.client else {
            return actions;
        };
        for request in client.requests.try_iter().take(16) {
            let response = match request {
                PresentationControl::Statistics {
                    connection,
                    id,
                } => {
                    if let Some(world) = self.world {
                        let mut records = Vec::new();
                        surfaces(world, &mut records);
                        let snapshot = statistics::snapshot(
                            statistics,
                            &records,
                            &self.totals,
                            readback_ms,
                            DeviceInfo {
                                api: client.api,
                                version: "",
                                renderer: &client.renderer,
                            },
                        );
                        PresentationOutput::Statistics {
                            connection,
                            id,
                            snapshot,
                        }
                    } else {
                        PresentationOutput::Failure("no completed presentation".into())
                    }
                }
                PresentationControl::NativeHtml {
                    connection,
                    id,
                    bytes,
                } => {
                    let result = NativeHtmlCommand::decode(&bytes).and_then(&mut html);
                    PresentationOutput::NativeHtml {
                        connection,
                        id,
                        result,
                    }
                }
                PresentationControl::Disconnect => {
                    let _ = html(NativeHtmlCommand::Disconnect);
                    actions.restore |= std::mem::take(&mut self.lost);
                    continue;
                }
                PresentationControl::Testing(test) if cfg!(feature = "instrumentation") => {
                    match test {
                        PresentationTesting::ContextLoss => {
                            self.lost = true;
                            self.world = None;
                            continue;
                        }
                        PresentationTesting::ContextRestore => {
                            actions.restore |= std::mem::take(&mut self.lost);
                            continue;
                        }
                        PresentationTesting::SurfaceCacheBudget {
                            bytes,
                        } => {
                            actions.cache_budget = Some(bytes as usize);
                            continue;
                        }
                        PresentationTesting::GlyphAtlasLimits {
                            ..
                        } => PresentationOutput::Failure(
                            "This renderer uses analytic paths without a glyph atlas".into(),
                        ),
                        PresentationTesting::ExhaustiveDrawChecks {
                            ..
                        } => PresentationOutput::Failure(
                            "GL error checks require a GL context".into(),
                        ),
                    }
                }
                _ => {
                    PresentationOutput::Failure("Unsupported offscreen presentation request".into())
                }
            };
            let _ = client.output.send(response);
        }
        actions
    }
}
