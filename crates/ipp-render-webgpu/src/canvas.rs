//! Prepare and batch compatible adjacent Canvas draws in publication order.
use crate::{
    assets::WebGpuTexture,
    canvas_device::{CanvasPipeline, CanvasProgram},
    device::Graphics,
    paths::PathCache,
    shaders::Program,
};
use ipp_core::{
    HostRuntime,
    systems::canvas::{CanvasPrimitive, CanvasSpace},
};
use ipp_render_scene::assets::AuthoredPaint;
use ipp_render_scene::canvas::*;
use ipp_render_scene::canvas_primitives::Coverage;
use std::rc::Rc;

pub(super) enum CanvasBinding<'a> {
    Layer(&'a wgpu::BindGroup, u32),
    Screen(&'a wgpu::BindGroup),
    Bitmap(&'a wgpu::BindGroup),
    Path {
        buffer: &'a wgpu::BindGroup,
        start: u32,
    },
}

pub(super) struct CanvasAssets<'a> {
    pub host: &'a HostRuntime,
    pub device: &'a Graphics,
    pub paths: &'a mut PathCache,
}

#[derive(Clone)]
pub(super) struct Run {
    pub start: u32,
    pub end: u32,
    pub pipeline: CanvasPipeline,
    /// Paint records referenced by the submitted vertices, in painter order.
    pub records: std::ops::Range<usize>,
    pub gui: bool,
    pub masked: bool,
    pub program: Option<Rc<CanvasProgram>>,
    pub image: Option<wgpu::BindGroup>,
    pub path: Option<wgpu::BindGroup>,
}

#[derive(Default)]
pub(super) struct Draws {
    pub owner: Option<u32>,
    pub vertices: Vec<CanvasVertex>,
    pub records: Vec<[f32; 4]>,
    pub runs: Vec<Run>,
    pub bundle_boundary: usize,
    pub failed: u32,
    pub mask_pixels: u32,
    pub target_size: Option<[u32; 2]>,
}

pub(super) struct CanvasPass<'a, 'b> {
    pub draws: &'a mut Draws,
    pub projection: &'a CanvasProjection<'b>,
    pub plot_target: Option<[u32; 2]>,
    pub light_offset: u32,
    pub mapping: u32,
}

impl CanvasPass<'_, '_> {
    pub(super) fn draw_image(
        &mut self,
        placement: &CanvasPlacement,
        image: CanvasBinding<'_>,
        extent: [f32; 2],
    ) {
        let paint = CanvasPaint::image(placement, extent);
        self.draw(placement, &paint, Some(image), None);
    }

    pub(super) fn primitive(
        &mut self,
        sources: &PaintSources<'_>,
        placement: &CanvasPlacement,
        space: Option<&CanvasSpace>,
        primitive: &CanvasPrimitive,
        assets: CanvasAssets<'_>,
    ) {
        let CanvasAssets {
            host,
            device,
            paths,
        } = assets;
        let failed = ipp_render_scene::canvas_primitives::PrimitivePass {
            host,
            device,
            paths,
            projection: self.projection,
            target_size: self.plot_target.or(self.draws.target_size),
        }
        .draw(
            sources,
            placement,
            space,
            primitive,
            |paint| AuthoredPaint::resolve(host, sources.publication(), paint, Program::canvas),
            |placement, paint, path, authored| {
                #[cfg(target_arch = "wasm32")]
                let web_binding;
                let image = match primitive {
                    CanvasPrimitive::Bitmap {
                        bitmap,
                        ..
                    } => {
                        let Some(texture) =
                            WebGpuTexture::allocation(host, sources.publication(), bitmap.to_u64())
                        else {
                            self.draws.failed += 1;
                            return;
                        };
                        Some(CanvasBinding::Bitmap(&texture.1))
                    }
                    #[cfg(target_arch = "wasm32")]
                    CanvasPrimitive::Html {
                        image,
                        ..
                    } => {
                        let Some(id) = image else {
                            return;
                        };
                        if host
                            .publication_web_image(sources.publication(), *id)
                            .is_none()
                        {
                            return;
                        }
                        let Some(binding) = device.web_images.borrow().binding(*id) else {
                            self.draws.failed += 1;
                            return;
                        };
                        web_binding = binding;
                        Some(CanvasBinding::Bitmap(&web_binding))
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    CanvasPrimitive::Html {
                        image,
                        ..
                    } => {
                        if image.is_some() {
                            self.draws.failed += 1;
                        }
                        return;
                    }
                    _ => path.map(|coverage| match coverage {
                        Coverage::Path(path) => CanvasBinding::Path {
                            buffer: &path.buffer,
                            start: path.start,
                        },
                        Coverage::Glyph(_, texture) => CanvasBinding::Bitmap(texture),
                    }),
                };
                self.draw(
                    placement,
                    paint,
                    image,
                    authored.map(AuthoredPaint::parameters),
                );
            },
        );
        self.draws.failed = self.draws.failed.saturating_add(failed);
    }

    fn draw(
        &mut self,
        placement: &CanvasPlacement,
        paint: &CanvasPaint,
        image: Option<CanvasBinding<'_>>,
        custom: Option<ipp_render_scene::assets::PaintParameters<'_, Rc<CanvasProgram>>>,
    ) {
        if placement.polygon.len() < 3 {
            return;
        }
        let Some(inverse) = placement.affine.inverse() else {
            return;
        };

        let screen = matches!(image, Some(CanvasBinding::Screen(_)));
        let start = self.draws.vertices.len();
        let analytic = if let CanvasProjection::Analytic(surface) = self.projection {
            let Some(primitive) =
                surface.draw(&placement.polygon, bounds(&placement.polygon), inverse)
            else {
                return;
            };
            let cover = primitive.draw.cover();
            for i in [0, 1, 2, 2, 1, 3] {
                let point = cover[i];
                self.draws.vertices.push(CanvasVertex {
                    clip: [point[0], point[1], 0.0, 1.0],
                    local: [(point[0] + 1.) * 0.5, (1. - point[1]) * 0.5],
                    world: primitive.mapping.ray_origin(point),
                    right: [0.; 3],
                    down: [0.; 3],
                    normal: [0.; 3],
                    slot: 0,
                });
            }
            Some(primitive)
        } else if custom.is_none()
            && let Some([a, b, c, d]) = self.projection.unlit_quad(placement, inverse)
        {
            self.draws.vertices.extend_from_slice(&[a, b, c, a, c, d]);
            None
        } else {
            self.projection
                .triangulate(placement, inverse, &mut self.draws.vertices);
            None
        };
        if self.draws.vertices.len() == start {
            return;
        }
        let slot = self.draws.records.len() as u32;
        for vertex in &mut self.draws.vertices[start..] {
            vertex.slot = slot;
        }
        self.draws
            .records
            .extend_from_slice(bytemuck::cast_slice(std::slice::from_ref(paint)));
        let selected = match image {
            Some(CanvasBinding::Layer(_, id)) => Some(id),
            _ => None,
        };
        let (image, path, offset) = match image {
            Some(CanvasBinding::Layer(bind, _)) => (Some(bind), None, 0),
            Some(CanvasBinding::Bitmap(bind) | CanvasBinding::Screen(bind)) => {
                (Some(bind), None, 0)
            }
            Some(CanvasBinding::Path {
                buffer,
                start,
            }) => (None, Some(buffer), start),
            None => (None, None, 0),
        };
        let address = self.draws.records.len();
        self.draws.records.push([
            offset as f32,
            self.light_offset as f32,
            0.0,
            self.mapping as f32,
        ]);
        // Split each ID into two exactly representable 16-bit floats in the floating-point paint records.
        let parts = |v: u32| [(v & 65535) as f32, (v >> 16) as f32];
        let owner = parts(self.draws.owner.unwrap_or(0));
        let layer = selected.map_or([-1.; 2], parts);
        self.draws
            .records
            .push([owner[0], owner[1], layer[0], layer[1]]);
        if let Some(custom) = &custom {
            self.draws.records.extend_from_slice(custom.values);
        }
        let pipeline = if let Some(analytic) = analytic {
            self.draws.records[address][2] = self.draws.records.len() as f32;
            self.draws.records.extend(analytic.draw.records());
            self.draws.records.extend(analytic.edges);
            if screen {
                CanvasPipeline::Screen
            } else {
                CanvasPipeline::Analytic
            }
        } else if self.projection.depth() {
            CanvasPipeline::DepthTested
        } else if paint.options[1] == 2. && selected.is_none() {
            CanvasPipeline::Panel
        } else {
            CanvasPipeline::Overlay
        };

        let rect = match (self.plot_target, pipeline, path, custom.as_ref()) {
            (Some(size), CanvasPipeline::DepthTested, Some(_), None) => {
                ipp_render_scene::path_masks::reserve(
                    &self.draws.vertices[start..],
                    size,
                    &mut self.draws.mask_pixels,
                )
            }
            _ => None,
        };
        if let Some(rect) = rect {
            // Unpainted paths use tint, leaving the first fill record free for sample addressing.
            self.draws.records[slot as usize + 2] = rect;
        }
        let masked = rect.is_some();
        let program = custom.map(|c| c.program);
        let end = self.draws.vertices.len() as u32;
        if self.draws.runs.len() > self.draws.bundle_boundary
            && let Some(run) = self.draws.runs.last_mut()
            && run.masked == masked
            && run.pipeline == pipeline
            && run.path.as_ref().zip(path).is_none_or(|(a, b)| a == b)
            && run.image.as_ref().zip(image).is_none_or(|(a, b)| a == b)
            && match (&run.program, program) {
                (None, None) => true,
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                _ => false,
            }
        {
            // Shape-only painters may share the image and path bindings of adjacent painters.
            if run.image.is_none() {
                run.image = image.cloned();
            }
            if run.path.is_none() {
                run.path = path.cloned();
            }
            run.end = end;
            run.records.end = self.draws.records.len();
        } else {
            self.draws.runs.push(Run {
                start: start as u32,
                end,
                records: slot as usize..self.draws.records.len(),
                gui: false,
                pipeline,
                masked,
                program: program.cloned(),
                image: image.cloned(),
                path: path.cloned(),
            });
        }
    }
}
