//! Prepare nested Camera targets in dependency order. A fullscreen Camera can
//! be drawn straight to the root behind the Canvas.

use ipp_core::{
    HostRuntime, OutputKind,
    systems::{camera::CameraPublication, geometry::frustum_planes},
};
use std::rc::Rc;

use super::{
    DrawResources, MetalRenderError, MetalRenderService, OutputSource, PreparedImage, RetainedImage,
};
use crate::canvas::{CanvasScene, camera_slots};

impl MetalRenderService {
    pub(super) fn prepare_children(
        &mut self,
        host: &HostRuntime,
        source: OutputSource,
        extent: [f64; 2],
        draw: &mut DrawResources<'_>,
        depth: u32,
    ) -> Result<(), MetalRenderError> {
        if depth >= 64 {
            draw.summary.fail();
            return Ok(());
        }
        match source.output.kind() {
            OutputKind::Canvas => {
                let scene = CanvasScene::new(host, source.output, source.publication)
                    .ok_or(MetalRenderError::InvalidCanvas)?;
                for slot in camera_slots(scene) {
                    if let Some((output, publication)) = scene.child(host, slot) {
                        let child = OutputSource {
                            output,
                            publication,
                        };
                        if output.kind() == OutputKind::Camera
                            && !(depth == 0
                                && draw
                                    .fullscreen
                                    .is_some_and(|(direct, _)| direct.output == output))
                        {
                            self.prepare_image(host, child, slot.physical_extent, draw, depth + 1)?;
                        } else {
                            self.prepare_children(
                                host,
                                child,
                                slot.physical_extent,
                                draw,
                                depth + 1,
                            )?;
                        }
                    }
                }
            }
            OutputKind::Camera => {
                // Dependencies must use the same camera-domain extent and
                // visibility as the eventual pass, including nested cameras.
                let camera = host
                    .output(source.publication, source.output)
                    .and_then(|chunk| chunk.data::<CameraPublication>())
                    .ok_or(MetalRenderError::InvalidCamera)?
                    .prepare_for_extent(extent)
                    .map_err(|_| MetalRenderError::InvalidCamera)?;
                let planes = frustum_planes(camera.view_projection);
                for visit in self.surfaces(host, source, &planes, None)? {
                    if visit.child.output.kind() == OutputKind::Camera {
                        let extent = visit
                            .edge
                            .surface_extent
                            .ok_or(MetalRenderError::InvalidCamera)?;
                        self.prepare_image(host, visit.child, extent, draw, depth + 1)?;
                    } else {
                        self.prepare_children(host, visit.child, extent, draw, depth + 1)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn prepare_image(
        &mut self,
        host: &HostRuntime,
        source: OutputSource,
        physical: [f64; 2],
        draw: &mut DrawResources<'_>,
        depth: u32,
    ) -> Result<(), MetalRenderError> {
        let key = DrawResources::image_key(source.output, physical);
        if draw.images.contains_key(&key) {
            return Ok(());
        }
        if depth >= 64
            || physical
                .iter()
                .any(|value| !value.is_finite() || *value <= 0.0)
        {
            draw.summary.fail();
            return Ok(());
        }

        let [w, h] = draw.viewport.map(f64::from);
        let scale = (w / physical[0]).min(h / physical[1]);
        let size = physical.map(|extent| (extent * scale).round().max(1.0) as u32);
        let pixels = u64::from(size[0]) * u64::from(size[1]);
        if draw.target_pixels + pixels > ipp_render_scene::surface_budget::TARGET_PIXELS {
            draw.summary.fail();
            return Ok(());
        }

        let target = self
            .targets
            .get_mut(&key)
            .filter(|image| image.size == size)
            .map(|image| {
                image.frame = self.frame_number;
                image.target.clone()
            });
        let target = match target {
            Some(target) => target,
            None => {
                let Some(target) = self.device.target(size, false).map(Rc::new) else {
                    draw.summary.fail();
                    return Ok(());
                };
                self.targets.insert(
                    key,
                    RetainedImage {
                        target: target.clone(),
                        size,
                        frame: self.frame_number,
                    },
                );
                target
            }
        };
        draw.target_pixels += pixels;
        self.prepare_children(host, source, physical, draw, depth)?;
        let siblings = std::mem::take(&mut draw.included);
        let result = self.camera_pass(host, source, physical, Some(&target), draw);
        let included = std::mem::replace(&mut draw.included, siblings);
        result?;
        draw.images.insert(
            key,
            PreparedImage {
                target,
                included,
            },
        );
        Ok(())
    }
}

pub(super) fn fullscreen_camera(
    host: &HostRuntime,
    scene: CanvasScene<'_>,
) -> Option<(OutputSource, [f64; 2])> {
    let (output, publication, size) =
        ipp_render_scene::canvas_images::fullscreen_camera(host, scene)?;
    Some((
        OutputSource {
            output,
            publication,
        },
        size,
    ))
}
