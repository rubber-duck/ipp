use ipp_core::{
    HostRuntime,
    systems::canvas::{CanvasPrimitive, CanvasSpace},
};
use ipp_render_scene::assets::AuthoredPaint;
use ipp_render_scene::canvas_primitives::Coverage;

use crate::{
    MetalFrameSummary,
    analytic_surface::AnalyticPrimitive,
    assets::MetalTexture,
    device::{CanvasBinding, CanvasCoverage, Device, Frame, PaintParameters},
    paths::PathCache,
    web_images::WebImages,
};

pub(crate) use ipp_render_scene::canvas::*;

pub(super) struct CanvasAssets<'a> {
    pub(super) host: &'a HostRuntime,
    pub(super) device: &'a Device,
    pub(super) paths: &'a mut PathCache,
    pub(super) web_images: &'a WebImages,
}

pub(super) struct CanvasPass<'a, 'b> {
    pub(super) frame: &'a mut Frame,
    pub(super) summary: &'a mut MetalFrameSummary,
    pub(super) projection: &'a CanvasProjection<'b>,
    pub(super) owner: u32,
    pub(super) plot: bool,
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
            web_images,
        } = assets;
        let run_start = self.summary.draw_calls;
        let failed = ipp_render_scene::canvas_primitives::PrimitivePass {
            host,
            device,
            paths,
            projection: self.projection,
            target_size: Some(self.frame.target_size),
        }
        .draw(
            sources,
            placement,
            space,
            primitive,
            |paint| AuthoredPaint::resolve(host, sources.publication(), paint, Some),
            |placement, paint, path, authored| {
                let image = match primitive {
                    CanvasPrimitive::Bitmap {
                        bitmap,
                        ..
                    } => {
                        let Some(texture) =
                            MetalTexture::allocation(host, sources.publication(), bitmap.to_u64())
                        else {
                            self.summary.fail();
                            return;
                        };
                        Some(CanvasBinding::Bitmap(texture))
                    }
                    CanvasPrimitive::Html {
                        image,
                        ..
                    } => {
                        let Some(texture) = image
                            .and_then(|id| web_images.resource(host, sources.publication(), id))
                        else {
                            return;
                        };
                        // Web images are already premultiplied in linear space.
                        paint.options[1] = 2.;
                        Some(CanvasBinding::Bitmap(texture))
                    }
                    _ => path.map(|coverage| match coverage {
                        Coverage::Path(path) => CanvasBinding::Path {
                            buffer: &path.buffer,
                            start: path.start,
                        },
                        Coverage::Glyph(_, texture) => CanvasBinding::Bitmap(texture),
                    }),
                };
                let before = self.summary.draw_calls;
                self.draw(
                    placement,
                    paint,
                    image,
                    authored.map(AuthoredPaint::parameters),
                );
                if self.summary.draw_calls > before
                    && matches!(
                        primitive,
                        CanvasPrimitive::Box { .. } | CanvasPrimitive::Glyphs { .. }
                    )
                {
                    self.frame.gui_submission(run_start == before);
                }
            },
        );
        self.summary.failed_draw_calls = self.summary.failed_draw_calls.saturating_add(failed);
    }

    fn draw(
        &mut self,
        placement: &CanvasPlacement,
        paint: &CanvasPaint,
        image: Option<CanvasBinding<'_>>,
        custom: Option<PaintParameters<'_>>,
    ) {
        if placement.polygon.len() < 3 {
            return;
        }
        let Some(inverse) = placement.affine.inverse() else {
            return;
        };

        if let CanvasProjection::Analytic(surface) = self.projection {
            let bounds = bounds(&placement.polygon);
            if let Some(analytic) = surface.draw(&placement.polygon, bounds, inverse) {
                self.submit(&[], paint, image, custom, Some(&analytic));
            }
            return;
        }
        // The strip uses the same diagonal as the triangle fan for all convex clipped quads.
        if custom.is_none()
            && let Some([a, b, c, d]) = self.projection.unlit_quad(placement, inverse)
        {
            self.submit(&[b, c, a, d], paint, image, custom, None);
            return;
        }
        if custom.is_some()
            && matches!(self.projection, CanvasProjection::Plane { .. })
            && let [a, b, c, d] = placement.polygon.as_ref()
            && let [Some(b), Some(c), Some(a), Some(d)] =
                [*b, *c, *a, *d].map(|p| self.projection.vertex(p, inverse.point(p)))
        {
            self.submit(&[b, c, a, d], paint, image, custom, None);
            return;
        }
        let mut vertices = std::mem::take(&mut self.frame.canvas_vertices);
        vertices.clear();
        self.projection
            .triangulate(placement, inverse, &mut vertices);
        if !vertices.is_empty() {
            self.submit(&vertices, paint, image, custom, None);
        }
        self.frame.canvas_vertices = vertices;
    }

    fn submit(
        &mut self,
        vertices: &[CanvasVertex],
        paint: &CanvasPaint,
        image: Option<CanvasBinding<'_>>,
        custom: Option<PaintParameters<'_>>,
        analytic: Option<&AnalyticPrimitive<'_>>,
    ) {
        if self.frame.canvas(
            vertices,
            paint,
            image,
            custom,
            CanvasCoverage {
                analytic,
                depth_test: self.projection.depth(),
                plot: self.plot,
                layer_owner: self.owner,
            },
        ) {
            self.summary.draw_calls = self.summary.draw_calls.saturating_add(1);
            let triangles = if analytic.is_some() || vertices.len() == 4 {
                2
            } else {
                vertices.len() / 3
            };
            self.summary.triangles = self.summary.triangles.saturating_add(triangles as u32);
        } else {
            self.summary.fail();
        }
    }
}
