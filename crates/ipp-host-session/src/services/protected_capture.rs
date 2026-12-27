//! Prepare a protected readback from exactly the publications used for
//! presentation. This runs before any bulk read is opened.
use ipp_core::systems::canvas::{CanvasPaintEntry, CanvasPart, CanvasPublication, CanvasSystem};
use ipp_core::systems::gui::presentation::GuiCanvasPublication;
use ipp_core::{HostRuntime, OutputRef, WorldPublicationId, WorldViewport};
use std::collections::BTreeSet;

pub(super) fn protect(
    host: &HostRuntime,
    output: OutputRef,
    root: WorldPublicationId,
    viewport: WorldViewport,
    pixels: &mut [u8],
) -> Option<()> {
    // Bound repeated work even for thousands of overlapping private labels.
    let mut remaining = pixels.len(); // Four full frames in pixels.
    let mut pending = vec![root];
    let mut visited = BTreeSet::new();

    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }

        let publication = host.publication(id)?;
        pending.extend(
            publication
                .attachments
                .iter()
                .filter_map(|edge| edge.publication),
        );

        let selection = OutputRef::canvas(publication.world);
        if let Some(chunk) = publication.output(selection) {
            let canvas = chunk.data::<CanvasPublication>()?;
            for entry in canvas.entries.iter() {
                if let CanvasPaintEntry::Primitive {
                    primitive,
                    space,
                    ..
                } = entry.as_ref()
                    && primitive.style().identity.part == CanvasPart::SensitiveText
                {
                    if id != root || selection != output {
                        return None;
                    }

                    let clip = primitive.style().clip;
                    let bounds = space.as_ref().map_or(clip, |s| s.affine.bounds(clip));
                    blackout(
                        viewport,
                        canvas.logical_extent,
                        bounds,
                        pixels,
                        &mut remaining,
                    )?;
                }
            }
        }

        let Some(chunk) = publication.chunk(CanvasSystem::ID) else {
            continue;
        };
        let gui = chunk.data::<GuiCanvasPublication>()?;

        for view in gui.views.values() {
            for field in view.controls.iter().filter(|control| control.sensitive) {
                // A child canvas can be a texture in a 3D scene, projected
                // more than once. Its local rectangle cannot protect that draw.
                if id != root || view.selection != output {
                    return None;
                }

                let canvas = publication.output(output)?.data::<CanvasPublication>()?;
                if view.input_revision != canvas.input_revision {
                    return None;
                }

                let hit = &field.hit;
                let bounds = hit
                    .space
                    .as_ref()
                    .map_or(hit.bounds, |space| space.affine.bounds(hit.bounds));
                blackout(
                    viewport,
                    canvas.logical_extent,
                    bounds,
                    pixels,
                    &mut remaining,
                )?;
            }
        }
    }

    Some(())
}

fn blackout(
    viewport: WorldViewport,
    [width, height]: [f32; 2],
    bounds: [f32; 4],
    pixels: &mut [u8],
    remaining: &mut usize,
) -> Option<()> {
    if !bounds.iter().all(|n| n.is_finite())
        || ![width, height].iter().all(|n| n.is_finite() && *n > 0.0)
    {
        return None;
    }

    // Round outwards including the anti-aliased edges. Cover the entire
    // control even when disabled, partially clipped, rotated or revealed.
    let [left, top, right, bottom] = bounds;
    let x = f64::from(viewport.width) / f64::from(width);
    let y = f64::from(viewport.height) / f64::from(height);
    let start = ((f64::from(left) * x).floor() - 1.0) as usize;
    let end = (((f64::from(right) * x).ceil() + 1.0) as usize).min(viewport.width as usize);
    let first = ((f64::from(top) * y).floor() - 1.0) as usize;
    let last = (((f64::from(bottom) * y).ceil() + 1.0) as usize).min(viewport.height as usize);

    if start < end && first < last {
        *remaining = remaining.checked_sub((end - start) * (last - first))?;
        let (rgba, _) = pixels.as_chunks_mut::<4>();
        for row in first..last {
            let at = row * viewport.width as usize;
            rgba[at + start..at + end].fill([0, 0, 0, 255]);
        }
    }

    Some(())
}
