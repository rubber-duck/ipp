//! Prepared indexed commands. Resource contents may change while their bindings remain valid.
/// Ordered bundle boundaries. Camera preparation indexes these by preceding
/// Surfaces. Composition translates them to Canvas run offsets before submission.
pub(super) type CameraBundles = Vec<(usize, wgpu::RenderBundle)>;

#[derive(PartialEq)]
pub(super) struct MeshCommand {
    pub after_surfaces: usize,
    pub pipeline: wgpu::RenderPipeline,
    pub groups: [wgpu::BindGroup; 4],
    pub vertices: [wgpu::Buffer; 3],
    pub index: wgpu::Buffer,
    pub offset: u64,
    pub indices: u32,
    pub instances: u32,
}

#[derive(Default)]
pub(super) struct CameraCommands {
    commands: Vec<MeshCommand>,
    format: Option<wgpu::TextureFormat>,
    bundles: CameraBundles,
    pub next: Vec<MeshCommand>,
}

impl CameraCommands {
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> &CameraBundles {
        if self.format != Some(format) || self.commands != self.next {
            self.bundles.clear();
            for group in self
                .next
                .chunk_by(|a, b| a.after_surfaces == b.after_surfaces)
            {
                let mut encoder =
                    device.create_render_bundle_encoder(&wgpu::RenderBundleEncoderDescriptor {
                        label: Some("Indexed Camera draws"),
                        color_formats: &[Some(format)],
                        depth_stencil: Some(wgpu::RenderBundleDepthStencil {
                            format: crate::device::DEPTH,
                            depth_read_only: false,
                            stencil_read_only: true,
                        }),
                        sample_count: 1,
                        multiview: None,
                    });
                let mut last = None::<&MeshCommand>;
                for cmd in group {
                    if last.is_none_or(|c| c.pipeline != cmd.pipeline) {
                        encoder.set_pipeline(&cmd.pipeline);
                    }
                    for (i, group) in cmd.groups.iter().enumerate() {
                        if last.is_none_or(|c| c.pipeline != cmd.pipeline || c.groups[i] != *group)
                        {
                            encoder.set_bind_group(i as u32, group, &[]);
                        }
                    }
                    for (i, buffer) in cmd.vertices.iter().enumerate() {
                        if last.is_none_or(|c| {
                            c.vertices[i] != *buffer || i == 2 && c.offset != cmd.offset
                        }) {
                            let offset = if i == 2 {
                                cmd.offset
                            } else {
                                0
                            };
                            encoder.set_vertex_buffer(i as u32, buffer.slice(offset..));
                        }
                    }
                    if last.is_none_or(|c| c.index != cmd.index) {
                        encoder.set_index_buffer(cmd.index.slice(..), wgpu::IndexFormat::Uint16);
                    }
                    encoder.draw_indexed(0..cmd.indices, 0, 0..cmd.instances);
                    last = Some(cmd);
                }
                self.bundles.push((
                    group[0].after_surfaces,
                    encoder.finish(&wgpu::RenderBundleDescriptor {
                        label: Some("Camera draw list"),
                    }),
                ));
            }
            self.format = Some(format);
            std::mem::swap(&mut self.commands, &mut self.next);
        }
        self.next.clear();
        &self.bundles
    }
}
