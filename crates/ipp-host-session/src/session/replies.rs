//! Session replies published after evaluation, correlated and charged to reliable output.

use crate::*;
use ipp_core::services::reliable_output::OutputClass;

/// Payload-free name for capacity failure reasons.
fn response_kind(body: &ResponseBody) -> &'static str {
    match body {
        ResponseBody::Frame {
            ..
        } => "frame",
        ResponseBody::Resources {
            ..
        } => "resources",
        ResponseBody::RuntimeFailure {
            ..
        } => "runtime-failure",
        ResponseBody::Batch(_) => "batch",
        ResponseBody::Error {
            ..
        } => "error",
        _ => "other",
    }
}

impl<P: HostServices> WorldSessionContext<'_, P> {
    pub(crate) fn record_runtime_failure(
        &mut self,
        scope: ipp_protocol::world::RuntimeFailureScope,
        faulted: bool,
        mut message: String,
    ) -> Result<(), String> {
        if message.len() > ipp_protocol::MAX_FAILURE_MESSAGE_BYTES {
            let mut end = ipp_protocol::MAX_FAILURE_MESSAGE_BYTES;
            while !message.is_char_boundary(end) {
                end -= 1;
            }
            message.truncate(end);
        }
        let failure = (scope, faulted, message.clone());
        if self.session.last_failure.as_ref() != Some(&failure) {
            self.queue_response(
                0,
                ResponseBody::RuntimeFailure {
                    scope,
                    faulted,
                    message,
                },
            )?;
            self.session.last_failure = Some(failure);
        }
        Ok(())
    }

    pub(crate) fn publish_report(
        &mut self,
        report: &mut ipp_core::WorldUpdateReport,
    ) -> Result<(), String> {
        self.session.prepared = false;
        let mut replies = std::mem::take(&mut self.session.replies);
        let origins: std::collections::BTreeSet<_> =
            self.session.request_origins.keys().copied().collect();
        for change in report.render_state_changes.iter().cloned() {
            self.queue_response(0, ResponseBody::RenderStateUpdatedEvent(change))?;
        }
        for page in report
            .physics_collisions
            .chunks(ipp_protocol::MAX_PHYSICS_COLLISIONS)
        {
            self.queue_response(0, ResponseBody::PhysicsCollisions(page.to_vec()))?;
        }
        for page in report
            .physics_callbacks
            .chunks(ipp_protocol::MAX_PHYSICS_COLLISIONS)
        {
            self.queue_response(0, ResponseBody::PhysicsCallbacks(page.to_vec()))?;
        }
        for page in report
            .physics_forces
            .chunks(ipp_protocol::MAX_PHYSICS_COLLISIONS)
        {
            self.queue_response(0, ResponseBody::PhysicsContactForces(page.to_vec()))?;
        }
        for page in report
            .physics_topology
            .chunks(ipp_protocol::MAX_PHYSICS_COLLISIONS)
        {
            self.queue_response(0, ResponseBody::PhysicsTopology(page.to_vec()))?;
        }
        if !report.playback_events.is_empty() {
            self.queue_response(
                0,
                ResponseBody::PlaybackEvents(report.playback_events.clone()),
            )?;
        }
        let mut controller_outcomes = report
            .animation_controller_outcomes
            .iter()
            .filter(|outcome| origins.contains(&outcome.request_id))
            .cloned()
            .collect::<VecDeque<_>>();
        let camera_requests: std::collections::BTreeSet<_> = replies
            .iter()
            .filter_map(|(id, reply)| {
                matches!(reply, WorldSessionReply::CompletedCameraNavigate { .. }).then_some(*id)
            })
            .collect();
        let session_id = self.session.id;
        let mut edits = report
            .physics_edits
            .iter()
            .filter(|e| e.session == session_id);
        let mut system_outcomes = report
            .system_command_outcomes
            .iter()
            .filter(|outcome| {
                outcome.session == self.session.id && !camera_requests.contains(&outcome.request_id)
            })
            .cloned()
            .collect::<VecDeque<_>>();
        let mut outcomes = report
            .outcomes
            .extract_if(.., |outcome| origins.contains(&outcome.batch_id));
        let result = (|| {
            for (request_id, reply) in replies.drain(..) {
                let body = match reply {
                    WorldSessionReply::CompletedCameraNavigate {
                        body,
                        tick,
                    } => {
                        self.queue_response_at(request_id, body, tick)?;
                        continue;
                    }
                    WorldSessionReply::CameraNavigate(_) => {
                        return Err("Camera navigation was not completed".into());
                    }
                    WorldSessionReply::PhysicsAction => {
                        let outcome = system_outcomes
                            .pop_front()
                            .ok_or("core did not publish system command outcome")?;
                        if outcome.request_id != request_id {
                            return Err("system command outcome correlation".into());
                        }
                        match outcome.result {
                            Ok(()) => {
                                let change = edits.next().ok_or("missing physics edit result")?;
                                if change.request != request_id {
                                    return Err("physics edit result correlation".into());
                                }
                                ResponseBody::PhysicsAction {
                                    revision: change.revision,
                                    pieces: change.pieces,
                                }
                            }
                            Err(reason) => ResponseBody::Error {
                                code: 1,
                                message: reason.to_string(),
                            },
                        }
                    }
                    WorldSessionReply::AnimationController => {
                        let outcome = controller_outcomes
                            .pop_front()
                            .ok_or_else(|| "core did not publish controller outcome".to_owned())?;
                        if outcome.request_id != request_id {
                            return Err("controller outcome correlation".to_owned());
                        }
                        match outcome.result {
                            Ok(id) => ResponseBody::AnimationController(id),
                            Err(reason) => ResponseBody::Error {
                                code: 1,
                                message: reason.to_string(),
                            },
                        }
                    }
                    WorldSessionReply::Batch {
                        operations,
                    } => {
                        let outcome = outcomes.next().ok_or_else(|| {
                            "core did not publish the submitted batch outcome".to_owned()
                        })?;
                        if operations != 0 {
                            if let Err(error) = &outcome.result {
                                ipp_core::diagnostic!(
                                    Warn,
                                    "[IPP {}] buffer.reject session={} request={} batch={} operations={} operation={:?} reason={}",
                                    P::NAME,
                                    self.session.id,
                                    request_id,
                                    outcome.batch_id,
                                    operations,
                                    error.operation,
                                    error.reason
                                );
                            } else {
                                ipp_core::diagnostic!(
                                    Debug,
                                    "[IPP {}] buffer.complete session={} request={} batch={} operations={}",
                                    P::NAME,
                                    self.session.id,
                                    request_id,
                                    outcome.batch_id,
                                    operations
                                );
                            }
                        }
                        ResponseBody::Batch(self.session.receipts.borrow().outcome(outcome)?)
                    }
                    WorldSessionReply::Inspect(query) => {
                        let (body, size) =
                            self.inspection_page(query, request_id, report.tick, report.time);
                        self.queue_reply(request_id, body, report.tick, size)?;
                        continue;
                    }
                    WorldSessionReply::LifecycleDiagnostics(query) => {
                        self.lifecycle_diagnostics(query)
                    }
                    WorldSessionReply::PhysicsRead(spec) => {
                        use ipp_core::systems::physics::PhysicsSystem;
                        match self
                            .world
                            .system::<PhysicsSystem>(PhysicsSystem::ID)
                            .ok_or(ipp_core::ErrorReason::UnsupportedAction)
                            .and_then(|physics| {
                                physics.read_batch(&spec, ipp_protocol::MAX_FIELD_BYTES)
                            }) {
                            Ok(hits) => ResponseBody::PhysicsRead(hits),
                            Err(reason) => ResponseBody::Error {
                                code: 1,
                                message: reason.to_string(),
                            },
                        }
                    }
                    WorldSessionReply::PhysicsQuery(spec) => {
                        use ipp_core::systems::physics::PhysicsSystem;
                        match self
                            .world
                            .system::<PhysicsSystem>(PhysicsSystem::ID)
                            .ok_or(ipp_core::ErrorReason::UnsupportedAction)
                            .and_then(|physics| physics.query_batch(&spec))
                        {
                            Ok(hits) => ResponseBody::PhysicsQuery(hits),
                            Err(reason) => ResponseBody::Error {
                                code: 1,
                                message: reason.to_string(),
                            },
                        }
                    }
                    WorldSessionReply::CompletedView(body) => body,
                    WorldSessionReply::GeometryPick(_) | WorldSessionReply::CameraProject(_) => {
                        return Err("Host did not resolve the completed-view query".into());
                    }
                    WorldSessionReply::Rejected(message) => ResponseBody::Error {
                        code: 1,
                        message,
                    },
                };
                self.queue_response(request_id, body)?;
            }
            Ok::<_, String>(())
        })();
        self.session.replies = replies;
        result?;
        if !system_outcomes.is_empty() {
            return Err("core published an uncorrelated system command outcome".into());
        }
        if outcomes.next().is_some() {
            return Err("core published an uncorrelated batch outcome".to_owned());
        }
        let mut resources = Vec::new();
        let mut resource_bytes = 29;
        for resource in report.resource_changes.iter().cloned() {
            // Include the largest status encoding so long references still fit
            // the transport frame. These chunks do not limit total asset demand.
            let size = 40
                + resource.source.len()
                + match &resource.status {
                    ipp_core::AssetResourceStatus::Failed(error) => error.len(),
                    _ => 0,
                };
            if !resources.is_empty()
                && (resources.len() == 128
                    || resource_bytes + size > ipp_protocol::MAX_MESSAGE_BYTES)
            {
                self.queue_response(
                    0,
                    ResponseBody::Resources {
                        resources,
                    },
                )?;
                resources = Vec::new();
                resource_bytes = 29;
            }
            resources.push(resource);
            resource_bytes += size;
        }
        if !resources.is_empty() {
            self.queue_response(
                0,
                ResponseBody::Resources {
                    resources,
                },
            )?;
        }
        self.session.progress = Some(reliable_output::progress::WorldProgress {
            tick: report.tick,
            time: report.time,
        });
        Ok(())
    }

    pub(crate) fn queue_response(
        &mut self,
        request_id: u64,
        body: ResponseBody,
    ) -> Result<(), String> {
        self.queue_response_at(request_id, body, self.world.tick())
    }

    pub(crate) fn queue_response_at(
        &mut self,
        request_id: u64,
        body: ResponseBody,
        tick: u64,
    ) -> Result<(), String> {
        self.queue_reply(request_id, body, tick, None)
    }

    fn queue_reply(
        &mut self,
        request_id: u64,
        mut body: ResponseBody,
        tick: u64,
        measured: Option<usize>,
    ) -> Result<(), String> {
        if !self.session.outbox.is_live() {
            return Err("World session output is closed".into());
        }

        let reservation = self.session.reply_reservations.remove(&request_id);
        let is_batch = matches!(body, ResponseBody::Batch(_));
        let request_id = if request_id == 0 {
            0
        } else {
            let (original, batch_id) = self
                .session
                .request_origins
                .remove(&request_id)
                .ok_or("World response has no session correlation")?;
            match &mut body {
                ResponseBody::Batch(outcome) => {
                    outcome.outcome.batch_id =
                        batch_id.ok_or("Batch response has no caller batch identity")?;
                }
                ResponseBody::GeometryPickResultEvent(outcome) => outcome.request_id = original,
                ResponseBody::CameraProjectResultEvent(outcome) => outcome.request_id = original,
                _ => {}
            }
            original
        };
        let mut response = Response {
            session: self.session.id,
            request_id,
            tick,
            body,
        };
        if matches!(response.body, ResponseBody::LifecycleDiagnostics(_)) {
            response.tick = 0;
        }
        let size = measured
            .map_or_else(|| ipp_protocol::world::encoded_response_size(&response), Ok)
            .or_else(|error| {
                if request_id == 0 || is_batch {
                    return Err(error);
                }
                response.body = ResponseBody::Error {
                    code: 3,
                    message: format!("response unavailable: {error}"),
                };
                ipp_protocol::world::encoded_response_size(&response)
            })
            .map_err(|error| error.to_string())?;
        let reservation = match reservation {
            Some(reservation) => Ok(reservation),
            None => reliable_output::ReplyReservation::new(
                self.session.reply_budget.clone(),
                OutputClass::Ordinary,
                size,
            )
            .map(|reservation| std::rc::Rc::new(std::cell::RefCell::new(reservation))),
        }
        .and_then(|reservation| {
            reservation.borrow_mut().reserve_bytes(size)?;
            Ok(reservation)
        });
        let reservation = match reservation {
            Ok(reservation) => reservation,
            Err(error) => {
                let usage = self.session.reply_budget.0.usage();
                return Err(format!(
                    "connection congestion: shared reliable output capacity exhausted: {error} body={} session={} request={request_id} size={size} entries={} bytes={} account={:?}",
                    response_kind(&response.body),
                    self.session.id,
                    usage.entries,
                    usage.bytes,
                    self.session.reply_budget.0.status(),
                ));
            }
        };
        let mut bytes = Vec::with_capacity(size);
        ipp_protocol::world::encode_response_into(&response, &mut bytes)
            .map_err(|error| error.to_string())?;
        self.session.outbox.observe_tick(response.tick);
        drop(response);
        reservation.borrow_mut().encoded(bytes.capacity());
        self.session.outbox.push_back(QueuedResponse {
            bytes: bytes.into(),
            reservation: reservation.into(),
        });
        Ok(())
    }
}
