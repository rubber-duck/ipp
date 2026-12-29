//! Bounded GPU frames and render passes issued by native and worker Hosts.

use ipp_protocol::host::profiling::{
    ProfileGpuAvailability, ProfileGpuCapability, ProfileGpuCapture, ProfileGpuEntity,
    ProfileGpuRecord, ProfileGpuSampling, ProfileGpuScope, ProfileGpuWorld,
};

const MAX_RECORDS: usize = 256;

/// Device-independent storage for an instrumented Host's GPU frame measurements.
pub struct FrameGpuCapture {
    capture: u64,
    host: u64,
    sampling: ProfileGpuSampling,
    capability: ProfileGpuCapability,
    records: Vec<ProfileGpuRecord>,
    dropped: u64,
}

impl FrameGpuCapture {
    /// Retain the requested sampling mode even when the device cannot fulfill it.
    pub fn new(
        capture: u64,
        host: u64,
        sampling: ProfileGpuSampling,
        capability: ProfileGpuCapability,
    ) -> Self {
        Self {
            capture,
            host,
            sampling,
            capability: match sampling {
                ProfileGpuSampling::Off => ProfileGpuCapability::Unsupported,
                ProfileGpuSampling::All if capability != ProfileGpuCapability::Timestamps => {
                    ProfileGpuCapability::Unsupported
                }
                _ => capability,
            },
            records: Vec::new(),
            dropped: 0,
        }
    }

    /// Whether a stop or cancellation belongs to the active generation.
    pub fn matches(&self, capture: u64) -> bool {
        self.capture == capture
    }

    /// Sampling mode to restore on a replacement device.
    pub fn sampling(&self) -> ProfileGpuSampling {
        self.sampling
    }

    /// Hardware timing enabled for this capture.
    pub fn capability(&self) -> ProfileGpuCapability {
        self.capability
    }

    /// Attach the issuing context and renderer frame ordinal to a terminal observation.
    pub fn record(&mut self, context: u64, frame: u64, availability: ProfileGpuAvailability) {
        if matches!(
            self.sampling,
            ProfileGpuSampling::Frame | ProfileGpuSampling::All
        ) {
            self.append(
                context,
                frame,
                ProfileGpuScope::Frame,
                None,
                None,
                availability,
            );
        }
    }

    /// Attribute a timed pass before returning from the draw, while the
    /// immutable World publication and profiling context are still live.
    /// Fused work across multiple Worlds leaves the owner absent.
    pub fn record_pass(
        &mut self,
        context: u64,
        frame: u64,
        scope: ProfileGpuScope,
        world: Option<ipp_core::WorldRef>,
        surface: Option<ipp_core::EntityId>,
        availability: ProfileGpuAvailability,
    ) {
        debug_assert_ne!(scope, ProfileGpuScope::Frame);
        if matches!(
            self.sampling,
            ProfileGpuSampling::Passes | ProfileGpuSampling::All
        ) {
            self.append(context, frame, scope, world, surface, availability);
        }
    }

    /// Account for records a bounded device-side pool could not issue.
    pub fn drop_records(&mut self, count: u64) {
        if self.capability != ProfileGpuCapability::Unsupported {
            self.dropped = self.dropped.saturating_add(count);
        }
    }

    fn append(
        &mut self,
        context: u64,
        frame: u64,
        scope: ProfileGpuScope,
        world: Option<ipp_core::WorldRef>,
        surface: Option<ipp_core::EntityId>,
        availability: ProfileGpuAvailability,
    ) {
        if self.capability == ProfileGpuCapability::Unsupported {
            return;
        }

        if self.records.len() == MAX_RECORDS {
            self.drop_records(1);
            return;
        }

        self.records.push(ProfileGpuRecord {
            capture: self.capture,
            host: self.host,
            context,
            frame,
            preparation: false,
            world: world.map(|reference| ProfileGpuWorld {
                id: reference.id().0,
                incarnation: reference.incarnation(),
                composition: ipp_core::profiling::world_profile_context(self.host, reference)
                    .map(|p| p.composition),
            }),
            surface: world.and(surface).map(|entity| ProfileGpuEntity {
                slot: entity.index(),
                generation: entity.generation(),
            }),
            scope,
            availability,
        });
    }

    /// Resolve a delayed readback against its original capture, context and
    /// frame. The pass order matches issuance, even if frames finish out of
    /// order. A duplicate completion cannot overwrite a terminal record.
    pub fn resolve_pending(
        &mut self,
        capture: u64,
        context: u64,
        frame: u64,
        frame_time: ProfileGpuAvailability,
        mut passes: impl Iterator<Item = ProfileGpuAvailability>,
    ) {
        if !self.matches(capture) {
            return;
        }

        for record in &mut self.records {
            if record.context != context || record.frame != frame {
                continue;
            }

            let result = if record.scope == ProfileGpuScope::Frame {
                Some(frame_time)
            } else {
                passes.next()
            };
            if record.availability == ProfileGpuAvailability::Pending
                && let Some(result) = result
            {
                record.availability = result;
            }
        }
    }

    /// Freeze this capture without waiting for the device.
    pub fn finish(mut self, capture: u64) -> ProfileGpuCapture {
        assert!(
            self.matches(capture),
            "GPU frame capture generation mismatch"
        );
        for record in &mut self.records {
            if record.availability == ProfileGpuAvailability::Pending {
                record.availability = ProfileGpuAvailability::Stopped;
            }
        }
        ProfileGpuCapture {
            sampling: self.sampling,
            capability: self.capability,
            availability: if self.capability == ProfileGpuCapability::Unsupported {
                ProfileGpuAvailability::Unsupported
            } else {
                ProfileGpuAvailability::Stopped
            },
            dropped_records: self.dropped,
            records: self.records,
            gl_calls: None,
        }
    }
}

#[cfg(test)]
#[path = "gpu_profiling_tests.rs"]
mod tests;
