//! Synchronous top-left RGBA8 copies for client captures and local presentation observations.

use super::{
    resources::{command_error, region},
    *,
};
use ipp_render_scene::readback::RgbaReadback;

pub(super) struct Readback<'a> {
    command: Gpu<dyn MTLCommandBuffer>,
    destination: RgbaReadback<'a>,
    buffer: Buffer,
    stride: usize,
}

impl<'a> Readback<'a> {
    pub(super) fn encode(
        dev: &Backend,
        command: &Gpu<dyn MTLCommandBuffer>,
        root: &Target,
        origin: [u32; 2],
        size: [u32; 2],
        pixels: &'a mut [u8],
    ) -> Result<Self, String> {
        let destination = RgbaReadback::new(root.size, origin, size, pixels)
            .ok_or("Invalid Metal readback extent")?;
        let [width, height] = size.map(|v| v as usize);
        let stride = uploads::aligned(width * 4);
        let buffer = dev
            .gpu
            .newBufferWithLength_options(stride * height, MTLResourceOptions::StorageModeShared)
            .ok_or("No readback buffer")?;
        let encoder = command.blitCommandEncoder().ok_or("No readback encoder")?;
        let mut rect = region(width, height);
        rect.origin.x = origin[0] as usize;
        rect.origin.y = origin[1] as usize;
        // SAFETY: The checked rectangle fits the root. Metal retains both resources
        // through completion and the aligned buffer covers every row exclusively.
        unsafe {
            encoder.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
                &root.color,
                0,
                0,
                rect.origin,
                rect.size,
                &buffer,
                0,
                stride,
                stride * height,
            )
        };
        encoder.endEncoding();
        Ok(Self {
            command: command.clone(),
            destination,
            buffer,
            stride,
        })
    }

    pub(super) fn copy_completed(self) -> Result<(), String> {
        if self.command.status() != MTLCommandBufferStatus::Completed {
            return Err(command_error(&self.command));
        }

        for (y, out) in self.destination.rows().enumerate() {
            // SAFETY: The encoding command completed successfully, so GPU writes ended.
            // This retained buffer covers each source row. Only initialized bytes
            // are copied into the disjoint, exclusively borrowed destination.
            unsafe {
                out.as_mut_ptr().copy_from_nonoverlapping(
                    self.buffer
                        .contents()
                        .cast::<u8>()
                        .as_ptr()
                        .add(y * self.stride),
                    out.len(),
                )
            }
        }
        Ok(())
    }
}

impl Device {
    pub(crate) fn read_region(
        &self,
        origin: [u32; 2],
        size: [u32; 2],
        pixels: &mut [u8],
    ) -> Result<(), String> {
        let dev = self.0.borrow();
        let root = dev.root.borrow();
        let root = root.as_ref().ok_or("Metal viewport not configured")?;
        let command = dev.queue.commandBuffer().ok_or("No Metal command buffer")?;
        let readback = Readback::encode(&dev, &command, root, origin, size, pixels)?;

        // Leave retirement and error reporting for the ordinary Host lifecycle.
        // On a full queue keep the same submission bound as a normal frame.
        let submitted = dev.submitted.borrow();
        if submitted.len() >= 3
            && let Some(oldest) = submitted.front()
        {
            oldest.commands.waitUntilCompleted();
        }
        command.commit();
        command.waitUntilCompleted();
        if let Some(failed) = submitted
            .iter()
            .find(|frame| frame.commands.status() == MTLCommandBufferStatus::Error)
        {
            return Err(command_error(&failed.commands));
        }
        readback.copy_completed()
    }
}
