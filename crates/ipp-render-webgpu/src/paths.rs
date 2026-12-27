use ipp_render_scene::glyph_atlas::{ATLAS_PAGE_SIZE, GlyphDevice};
use ipp_render_scene::glyph_images::{GlyphInstance, GlyphPass};
use wgpu::util::DeviceExt;

use crate::{canvas_device::RecordBuffer, device::Graphics as Device};

pub(super) type PathCache = ipp_render_scene::path_cache::PathCache<PathPages>;

const PATH_PAGE_RECORDS: usize = 64 * 1024;

/// Append to unused ranges only. Paths and submitted WebGPU commands retain
/// old pages independently of the current allocation cursor.
#[derive(Default)]
pub(super) struct PathPages {
    current: Option<RecordBuffer>,
    next_record: usize,
}

impl ipp_render_scene::path_cache::PathPages for PathPages {
    type Device = Device;
    type GlyphPages = GlyphPages;
    type Buffer = wgpu::BindGroup;

    fn same_buffer(a: &wgpu::BindGroup, b: &wgpu::BindGroup) -> bool {
        a == b
    }

    fn rasterize(gpu: &Device, passes: &[GlyphPass<'_, Self>]) -> Result<(), &'static str> {
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Glyph atlas"),
            });
        for page in passes {
            let buffer = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Glyph instances"),
                    contents: bytemuck::cast_slice(&page.instances),
                    usage: wgpu::BufferUsages::VERTEX,
                });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Glyph atlas"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &page.page.0,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if page.clear {
                            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&gpu.canvas.glyphs);
            pass.set_vertex_buffer(0, buffer.slice(..));
            for (paths, instances) in &page.draws {
                pass.set_bind_group(0, *paths, &[]);
                pass.draw(0..4, instances.clone());
            }
        }

        // Canvas commands are recorded but not submitted. Queue order makes all
        // new coverage available to them, including offscreen Canvas consumers.
        gpu.queue.submit([encoder.finish()]);
        Ok(())
    }

    fn upload(&mut self, device: &Device, data: &[[f32; 4]]) -> Option<(wgpu::BindGroup, u32)> {
        let limit = RecordBuffer::limit(&device.device);
        if data.len() > limit {
            return None;
        }
        let page_size = PATH_PAGE_RECORDS.min(limit);
        if data.len() > page_size {
            let table = RecordBuffer::new(device, 2, data.len());
            table.write(&device.queue, 0, data);
            return Some((table.bind, 0));
        }
        if self.current.is_none() || self.next_record + data.len() > page_size {
            self.current = Some(RecordBuffer::new(device, 2, page_size));
            self.next_record = 0;
        }
        let page = self.current.as_ref()?;
        let start = self.next_record;
        page.write(&device.queue, start, data);
        self.next_record += data.len();
        Some((page.bind.clone(), start as u32))
    }
}

#[derive(Default)]
pub(super) struct GlyphPages;

impl GlyphDevice for GlyphPages {
    type Context = Device;
    type GlyphAtlasPage = (wgpu::TextureView, wgpu::BindGroup);
    type Texture = wgpu::BindGroup;
    type Error = ();

    fn create(&self, gpu: &Device) -> Result<Self::GlyphAtlasPage, ()> {
        let texture = gpu
            .device
            .create_texture(&crate::device::texture_descriptor(
                "IPP glyph coverage",
                [ATLAS_PAGE_SIZE; 2],
                wgpu::TextureFormat::R8Unorm,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            ));
        let view = texture.create_view(&Default::default());
        let binding = gpu.canvas.bind(&gpu.device, &view);
        Ok((view, binding))
    }

    fn glyph_atlas_texture(page: &Self::GlyphAtlasPage) -> &wgpu::BindGroup {
        &page.1
    }

    fn error(_: &'static str) {}
}

pub(super) fn glyph_pipeline(
    device: &wgpu::Device,
    paths: &wgpu::BindGroupLayout,
    vertex: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    let label = Some("Glyph atlas");
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label,
        bind_group_layouts: &[Some(paths)],
        ..Default::default()
    });
    let fragment = crate::shaders::shader_module(
        device,
        wgpu::ShaderModuleDescriptor {
            label,
            source: wgpu::ShaderSource::Glsl {
                shader: include_str!("glyph.frag")
                    .replace("// IPP_PATH_COVERAGE", include_str!("path-coverage.glsl"))
                    .into(),
                stage: wgpu::naga::ShaderStage::Fragment,
                defines: &[],
            },
        },
    );
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label,
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: vertex,
            entry_point: Some("glyph_vertex"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<GlyphInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0=>Float32x4, 1=>Float32x4, 2=>Uint32],
            })],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &fragment,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::TextureFormat::R8Unorm.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}
