//! Native top-left RGBA8 copies for client captures and local presentation observations.

use crate::device::{Graphics, Target};
use ipp_render_scene::readback::RgbaReadback;
use std::sync::mpsc;

pub(super) struct Readback<'a> {
    region: RgbaReadback<'a>,
    buffer: wgpu::Buffer,
    stride: usize,
}

impl<'a> Readback<'a> {
    pub(super) fn encode(
        target: &Target,
        gpu: &Graphics,
        encoder: &mut wgpu::CommandEncoder,
        region: RgbaReadback<'a>,
    ) -> Self {
        let [x, y] = region.origin();
        let [width, height] = region.size();
        let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("IPP capture"),
            size: u64::from(stride) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut source = target.color.as_image_copy();
        source.origin = wgpu::Origin3d {
            x,
            y,
            z: 0,
        };
        encoder.copy_texture_to_buffer(
            source,
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        Self {
            region,
            buffer,
            stride: stride as usize,
        }
    }

    pub(super) fn complete(
        self,
        gpu: &Graphics,
        index: wgpu::SubmissionIndex,
    ) -> Result<(), String> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = tx.send(result);
            });
        gpu.wait(index)?;
        rx.try_recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;

        let bytes = self
            .buffer
            .slice(..)
            .get_mapped_range()
            .map_err(|e| e.to_string())?;
        for (dst, src) in self.region.rows().zip(bytes.chunks_exact(self.stride)) {
            dst.copy_from_slice(&src[..dst.len()]);
        }
        drop(bytes);
        self.buffer.unmap();
        gpu.check()
    }
}
