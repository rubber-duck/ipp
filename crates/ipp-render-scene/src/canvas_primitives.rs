//! Prepare clipped primitives and path coverage in publication order.
//! Devices supply paint bindings and submit each draw while its path is borrowed.

use crate::{
    canvas::{
        CanvasPaint, CanvasPlacement, CanvasProjection, PaintSources, box_paint, corners, decoded,
        intersect, linear, plane_pixel_extent, tint,
    },
    glyph_atlas::{GlyphAtlasEntry, GlyphKey, select_resolution_band},
    path_cache::{PathCache, PathPages, UploadedPath},
};
use ipp_core::{
    HostRuntime,
    services::asset_management::formats::{drawing::DrawingAsset, font::FontAsset},
    systems::canvas::{
        CanvasAffine, CanvasPaintInstance, CanvasPrimitive, CanvasShapeFill, CanvasSpace,
    },
};

/// Coverage for one painter-ordered draw. Page coordinates are in font units.
pub enum Coverage<'a, B> {
    /// Analytic quadratic or stroke data.
    Path(&'a UploadedPath<B>),
    /// Prefiltered glyph coverage on a single-channel page.
    Glyph(GlyphAtlasEntry, &'a B),
}

/// Device resources and projection used by one primitive, including all its glyphs or layers.
pub struct PrimitivePass<'a, P: PathPages> {
    /// Publication and asset owner.
    pub host: &'a HostRuntime,
    /// Upload target for uncached paths.
    pub device: &'a P::Device,
    /// Retained coverage for the device.
    pub paths: &'a mut PathCache<P>,
    /// Projection from the containing Canvas.
    pub projection: &'a CanvasProjection<'a>,
    /// Pixel dimensions where plane coverage can be tightened.
    pub target_size: Option<[u32; 2]>,
}

impl<P: PathPages> PrimitivePass<'_, P> {
    /// Resolve an authored paint only for visible primitives. Returns the number of failed draws.
    pub fn draw<T>(
        self,
        sources: &PaintSources<'_>,
        placement: &CanvasPlacement,
        space: Option<&CanvasSpace>,
        primitive: &CanvasPrimitive,
        resolve: impl FnOnce(&CanvasPaintInstance) -> Option<T>,
        mut emit: impl FnMut(
            &CanvasPlacement,
            &mut CanvasPaint,
            Option<Coverage<'_, P::Buffer>>,
            Option<&T>,
        ),
    ) -> u32 {
        let Self {
            host,
            device,
            paths,
            projection,
            target_size,
        } = self;
        let mut style = *primitive.style();
        style.opacity *= placement.opacity;
        if style.opacity <= 0.0 || style.scale.contains(&0.0) {
            return 0;
        }

        let Some(placement) = placement.clipped(space, style.clip) else {
            return 0;
        };

        let target = match primitive {
            CanvasPrimitive::Path {
                paint,
                ..
            } => *paint,
            CanvasPrimitive::Box {
                fill:
                    CanvasShapeFill::Paint {
                        paint,
                        ..
                    },
                ..
            } => Some(*paint),
            _ => None,
        };
        let authored = target.and_then(|id| sources.paint(id)).and_then(resolve);
        let mut failed = 0;
        let mut draw_path = |local: CanvasAffine, coverage: Coverage<'_, P::Buffer>, color| {
            let Some(inverse) = local.inverse() else {
                return;
            };
            let clip = inverse.bounds(style.clip);
            let mut paint = CanvasPaint {
                tint: color,
                clip,
                ..Default::default()
            };
            let placed = match &coverage {
                Coverage::Path(path) => {
                    paint.options = [0.0, path.mode, 0.0, path.radius];
                    if authored.is_some() {
                        let [l, t, r, b] = path.bounds;
                        paint.paint_origin_scale = [l, t, 1., 1.];
                        paint.paint_size_opacity = [r - l, b - t, style.opacity, 1.];
                    }
                    path_placement(&placement, local, path.bounds, projection, target_size)
                }
                Coverage::Glyph(entry, _) => {
                    let [l, t, r, b] = entry.font_bounds;
                    let [u, v, u1, v1] = entry.uv;
                    let sx = (u1 - u) / (r - l);
                    let sy = (v - v1) / (b - t);
                    // The atlas layout uses GL's bottom-left origin. These pages are
                    // rendered from row zero in increasing font Y order.
                    paint.paint_origin_scale = [u - l * sx, 1. - v - t * sy, sx, sy];
                    paint.options[1] = 2.5;
                    paint.bounds = [0., 0., 1., 1.];
                    let affine = placement.affine.compose(local);
                    let content = corners(entry.font_bounds).map(|p| affine.point(p));
                    CanvasPlacement {
                        affine,
                        polygon: intersect(placement.polygon.clone(), &content),
                        opacity: placement.opacity,
                    }
                }
            };
            emit(&placed, &mut paint, Some(coverage), authored.as_ref());
        };

        let (size, mut paint) = match primitive {
            CanvasPrimitive::Box {
                size,
                corner_radius,
                border_width,
                border_color,
                fill,
                glow,
                shape,
                ..
            } => {
                let scale = style.scale.map(f32::abs);
                let size = [size[0] * scale[0], size[1] * scale[1]];
                let mut paint = box_paint(
                    &style,
                    size,
                    *corner_radius,
                    *border_width,
                    *border_color,
                    *fill,
                    *shape,
                );
                if let CanvasShapeFill::Paint {
                    color,
                    data,
                    bounds,
                    ..
                } = fill
                    && authored.is_some()
                {
                    let [x, y, w, h] =
                        bounds.unwrap_or([0.0, 0.0, size[0] / scale[0], size[1] / scale[1]]);
                    let mut input = style;
                    input.opacity = 1.0;
                    paint.fill[0] = tint(&input, *color);
                    paint.options[0] += 5.0;
                    paint.paint_origin_scale = [x * scale[0], y * scale[1], scale[0], scale[1]];
                    paint.paint_size_opacity = [w, h, style.opacity, 1.0];
                    paint.paint_data = *data;
                }
                if let Some(glow) = glow {
                    let length = scale[0].max(scale[1]);
                    paint.glow = [
                        0.0,
                        glow.inner_radius * length,
                        glow.radius * length,
                        glow.falloff,
                    ];
                    paint.glow_color = tint(&style, glow.color);
                    paint.glow_color[3] *= glow.intensity;
                }
                (size, paint)
            }
            CanvasPrimitive::Bitmap {
                size,
                ..
            }
            | CanvasPrimitive::Html {
                size,
                ..
            } => {
                let size = [
                    size[0] * style.scale[0].abs(),
                    size[1] * style.scale[1].abs(),
                ];
                let paint = CanvasPaint {
                    tint: tint(&style, [1.0; 4]),
                    bounds: [0.0, 0.0, size[0], size[1]],
                    options: [0.0, 1.0, 0.0, 0.0],
                    ..Default::default()
                };
                (size, paint)
            }
            CanvasPrimitive::Glyphs {
                font,
                font_size,
                glyphs,
                ..
            } => {
                let Some(data) = decoded::<FontAsset>(host, sources.publication(), *font) else {
                    return 1;
                };
                let unit = *font_size / data.units_per_em() as f32;
                let band = target_size.and_then(|size| {
                    let CanvasProjection::Plane {
                        ..
                    } = projection
                    else {
                        return None;
                    };
                    let at = |dy| {
                        let p = placement
                            .affine
                            .point([style.position[0], style.position[1] + dy]);
                        let [x, y, _, w] = projection.vertex(p, [0.; 2])?.clip;
                        (w > 0.).then_some([x / w, y / w])
                    };
                    let a = at(0.)?;
                    let b = at(font_size * style.scale[1])?;
                    let height = ((a[0] - b[0]) * size[0] as f32)
                        .hypot((a[1] - b[1]) * size[1] as f32)
                        * 0.5;
                    select_resolution_band(height, None)
                });
                for glyph in glyphs.iter() {
                    let Some(outline) = data.glyph(glyph.glyph_id) else {
                        continue;
                    };
                    let origin = std::array::from_fn(|i| {
                        style.position[i] + style.scale[i] * glyph.position[i]
                    });
                    let scale = [unit * style.scale[0], -unit * style.scale[1]];
                    let local = CanvasAffine::axis_aligned(origin, scale);
                    let color = style.glyph_tint(glyph);
                    if color[3] <= 0. || !overlaps(style.clip, local.bounds(outline.bounds)) {
                        continue;
                    }
                    let tint = [color[0], color[1], color[2], color[3] * style.opacity];
                    if let Some(resolution_band) = band {
                        let key = GlyphKey {
                            font_key: *font,
                            glyph_id: glyph.glyph_id,
                            resolution_band,
                        };
                        if let Some((entry, texture)) =
                            paths.glyph_image(device, key, outline, data.units_per_em())
                        {
                            draw_path(local, Coverage::Glyph(entry, texture), tint);
                            continue;
                        }
                    }

                    match paths.glyph(device, *font, glyph.glyph_id, &outline.contours) {
                        Ok(Some(path)) => draw_path(local, Coverage::Path(path), tint),
                        Ok(None) => (),
                        Err(_) => failed += 1,
                    }
                }
                return failed;
            }
            CanvasPrimitive::Drawing {
                drawing,
                ..
            } => {
                let Some(data) = decoded::<DrawingAsset>(host, sources.publication(), *drawing)
                else {
                    return 1;
                };
                let local =
                    CanvasAffine::axis_aligned(style.position, [style.scale[0], -style.scale[1]]);
                for (i, layer) in data.layers().iter().enumerate() {
                    let path = match paths.drawing(device, *drawing, i as u32, layer) {
                        Ok(Some(path)) => path,
                        Ok(None) => continue,
                        Err(_) => {
                            failed += 1;
                            continue;
                        }
                    };

                    let [r, g, b, a] = layer.color.map(|v| f32::from(v) / 255.0);
                    draw_path(
                        local,
                        Coverage::Path(path),
                        tint(&style, [linear(r), linear(g), linear(b), a]),
                    );
                }
                return failed;
            }
            CanvasPrimitive::Path {
                path,
                ..
            } => {
                let path = match paths.plot(device, path) {
                    Ok(Some(path)) => path,
                    Ok(None) => return 0,
                    Err(_) => return 1,
                };

                let mut input = style;
                if authored.is_some() {
                    input.opacity = 1.0;
                }
                let local = CanvasAffine::axis_aligned(style.position, style.scale);
                draw_path(local, Coverage::Path(path), tint(&input, [1.; 4]));
                return 0;
            }
        };

        if size.iter().any(|v| !v.is_finite() || *v <= 0.0) {
            return 0;
        }

        let local = CanvasAffine::axis_aligned(style.position, style.scale.map(f32::signum));
        let affine = placement.affine.compose(local);
        paint.clip = local
            .inverse()
            .expect("signs are nonzero")
            .bounds(style.clip);

        // Derivatives in the fragment cover the analytic contour and its glow.
        let margin = if matches!(primitive, CanvasPrimitive::Box { .. }) {
            paint.glow[2].max(0.0) + 2.0
        } else {
            0.0
        };
        let content = corners([-margin, -margin, size[0] + margin, size[1] + margin])
            .map(|point| affine.point(point));
        let polygon = intersect(placement.polygon, &content);
        let placement = CanvasPlacement {
            affine,
            polygon,
            opacity: placement.opacity,
        };
        emit(&placement, &mut paint, None, authored.as_ref());
        0
    }
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[1] < b[3] && b[0] < a[2] && b[1] < a[3]
}

fn path_placement(
    placement: &CanvasPlacement,
    local: CanvasAffine,
    [l, t, r, b]: [f32; 4],
    projection: &CanvasProjection<'_>,
    target_size: Option<[u32; 2]>,
) -> CanvasPlacement {
    let affine = placement.affine.compose(local);
    let margin = ((r - l).max(b - t) / 16.0).max(1.0);
    // Each coverage tap is at most a quarter pixel along either screen axis.
    // Allow a full pixel for raster rounding, bounded by the existing path envelope.
    let [mx, my] = target_size
        .and_then(|size| plane_pixel_extent(projection, affine, size))
        .map_or([margin; 2], |pixel| pixel.map(|v| v.min(margin)));
    let content = corners([l - mx, t - my, r + mx, b + my]).map(|point| affine.point(point));
    let polygon = intersect(placement.polygon.clone(), &content);
    CanvasPlacement {
        affine,
        polygon,
        opacity: placement.opacity,
    }
}
