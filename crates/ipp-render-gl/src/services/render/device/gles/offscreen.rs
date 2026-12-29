//! Offscreen presentation has no swap chain to bound outstanding GPU work.
//! Keep these fences separate from image retirement and capture lifetimes.

use super::GlesRenderDevice;
use crate::{RenderDevice, RenderError, RenderService};
use std::collections::VecDeque;

const MAX_FRAMES: usize = 2;

#[derive(Default)]
pub(super) struct OffscreenFrames {
    fences: VecDeque<u64>,
    needs_drain: bool,
}

impl RenderService<GlesRenderDevice> {
    /// Start a new offscreen selection, even if its output and size match
    /// the previous binding. The first draw must establish every pixel.
    pub fn select_offscreen_target(&mut self) {
        self.root_damage = None;
        self.retain_root_canvas = true;
    }

    /// Poll before preparing a selected offscreen draw. A busy context needs
    /// another Host iteration, without issuing or acknowledging a presentation.
    pub fn offscreen_frame_ready(&mut self) -> Result<bool, RenderError> {
        let result = self.device.borrow_mut().offscreen_frame_ready();
        if result.is_err() {
            self.root_damage = None;
        }
        result
    }

    /// Account for all submitted work, including a partially failed draw.
    /// No fence is valid after actual context loss.
    pub fn finish_offscreen_submission(
        &mut self,
        result: &Result<crate::RenderFrameSummary, RenderError>,
    ) -> Result<(), RenderError> {
        let mut device = self.device.borrow_mut();
        if matches!(result, Err(RenderError::ContextLost)) {
            self.root_damage = None;
            device.forget_lost_fences();
            return Ok(());
        }
        let submitted = device.fence_offscreen_frame();
        if submitted.is_err() {
            self.root_damage = None;
        }
        submitted
    }

    /// A live detach can reuse this context. Complete work before invalidating
    /// the old presentation generation, even if no further draw is requested.
    pub fn drain_offscreen_frames(&mut self) -> Result<(), RenderError> {
        self.root_damage = None;
        self.device.borrow_mut().drain_offscreen_frames()
    }
}

impl GlesRenderDevice {
    pub(super) fn forget_lost_fences(&mut self) {
        self.completion_fences.clear();
        self.offscreen = OffscreenFrames::default();
    }

    pub(super) fn offscreen_frame_ready(&mut self) -> Result<bool, RenderError> {
        if self.offscreen.needs_drain {
            self.drain_offscreen_frames()?;
        }
        if self.offscreen.fences.len() < MAX_FRAMES {
            return Ok(true);
        }

        let oldest = self.offscreen.fences[0];
        match self.poll_fence(oldest) {
            Ok(true) => {
                self.offscreen.fences.pop_front();
                self.delete_fence(oldest);
                Ok(true)
            }
            Ok(false) => Ok(false),
            Err(error) => {
                self.offscreen.needs_drain = !matches!(error, RenderError::ContextLost);
                Err(error)
            }
        }
    }

    pub(super) fn fence_offscreen_frame(&mut self) -> Result<(), RenderError> {
        if self.offscreen.fences.len() >= MAX_FRAMES {
            self.offscreen.needs_drain = true;
            return Err(RenderError::RenderDevice(
                "Offscreen frame capacity exceeded".into(),
            ));
        }
        match self.create_fence() {
            Ok(fence) => {
                self.offscreen.fences.push_back(fence);
                Ok(())
            }
            Err(error) => {
                // A failed insertion leaves work with no retirement signal.
                // Never admit another frame until it has actually completed.
                self.offscreen.needs_drain = !matches!(error, RenderError::ContextLost);
                Err(error)
            }
        }
    }

    pub(super) fn drain_offscreen_frames(&mut self) -> Result<(), RenderError> {
        if self.offscreen.needs_drain || !self.offscreen.fences.is_empty() {
            if let Err(error) = self.finish_submitted_work() {
                if matches!(error, RenderError::ContextLost) {
                    self.forget_lost_fences();
                }
                return Err(error);
            }
            while let Some(fence) = self.offscreen.fences.pop_front() {
                self.delete_fence(fence);
            }
            self.offscreen.needs_drain = false;
        }
        Ok(())
    }
}
