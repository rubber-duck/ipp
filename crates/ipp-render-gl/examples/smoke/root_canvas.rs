//! Compare each incremental offscreen submission with an independent full
//! repaint of the same completed publication, including every untouched pixel.

use super::canvas_publications::{canvas, layered_shape, style};
use super::egl::Context;
use super::publications::{apply, save};
use ipp_core::components::CanvasStyle;
use ipp_core::{
    Command, EntityPlacementRef, EntityRef, HostRuntime, OutputPublicationObservation,
    WorldViewport,
};
use ipp_render_gl::{GlesRenderDevice, RenderService};
use std::path::Path;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn run(
    renderer: &mut RenderService<GlesRenderDevice>,
    context: &Context,
    output: &Path,
) -> Result<()> {
    let mut host = HostRuntime::new();
    let _tasks = super::task_scheduler::SmokeAssetTasks::install(&mut host);
    renderer.install(&mut host)?;
    let world = host.create_world(Default::default(), &super::selection::panel())?;
    let root = canvas(&mut host, world, 100.)?;
    let viewport = WorldViewport {
        width: 256,
        height: 256,
        device_pixel_ratio: 2.,
    };
    host.set_root_output(root, viewport)?;
    renderer.select_offscreen_target();

    // A disjoint layer ensures that a test silently falling back to full
    // repaint on every edit submits detectably more geometry.
    layered_shape(&mut host, root, [100., 112.], [20., 12.], [1., 1., 1.], 0)?;
    let bottom = layered_shape(&mut host, root, [12., 8.], [54., 30.], [0., 0., 1.], 1)?;
    let top = layered_shape(&mut host, root, [16., 14.], [38., 30.], [1., 0., 0.], 1)?;
    let move_top = |host: &mut HostRuntime, x| {
        style(
            host,
            world,
            top,
            CanvasStyle {
                x,
                y: 14.25,
                layer: 1,
                alpha: 0.45,
                green: 0.,
                blue: 0.,
                clipped: true,
                clip_min_x: 3.,
                clip_min_y: 1.,
                clip_max_x: 28.,
                clip_max_y: 26.,
                ..Default::default()
            },
        )
    };

    let mut previous = None;
    let mut compare = |host: &mut HostRuntime,
                       renderer: &mut RenderService<GlesRenderDevice>,
                       size: WorldViewport,
                       name: &str,
                       partial: bool|
     -> Result<()> {
        let report = host.frame(0.)?;
        assert!(report.publication_errors.is_empty());
        assert!(report.worlds.values().all(std::result::Result::is_ok));
        let publication = host.root_output(world).unwrap().2;
        renderer.prepare(host, Some((root, publication)))?;
        let mut observed = [OutputPublicationObservation {
            output: root,
            publication: None,
        }];
        let actual = renderer.draw_observed(host, root, publication, size, 0., &mut observed)?;
        assert_eq!(observed[0].publication, Some(publication), "{name}");
        assert_eq!(actual.failed_draw_calls, 0, "{name}");
        let pixels = context.capture()?;

        renderer.select_offscreen_target();
        let full = renderer.draw(host, root, publication, size, 0.)?;
        assert_eq!(full.failed_draw_calls, 0);
        let reference = context.capture()?;
        if pixels != reference {
            save(output, &format!("root-{name}-actual"), &pixels)?;
            save(output, &format!("root-{name}-full"), &reference)?;
            return Err(format!("offscreen Canvas differs after {name}").into());
        }
        assert!(
            previous.as_ref() != Some(&pixels),
            "no visual change after {name}"
        );
        previous = Some(pixels);
        assert!(full.triangles > 0 && actual.triangles <= full.triangles);
        assert_eq!(
            actual.triangles < full.triangles,
            partial,
            "{name}: {} of {} triangles",
            actual.triangles,
            full.triangles
        );
        Ok(())
    };

    move_top(&mut host, 16.)?;
    compare(&mut host, renderer, viewport, "first", false)?;
    move_top(&mut host, 27.5)?;
    host.frame(0.)?; // Skip a publication while the GPU is busy.
    move_top(&mut host, 39.75)?;
    compare(&mut host, renderer, viewport, "motion", true)?;
    apply(
        &mut host,
        world,
        vec![Command::PlaceEntity {
            entity: EntityRef::Handle(top),
            placement: EntityPlacementRef {
                parent: None,
                before: Some(EntityRef::Handle(bottom)),
            },
        }],
    )?;
    compare(&mut host, renderer, viewport, "reorder", true)?;
    let inserted = layered_shape(&mut host, root, [8., 20.], [14., 18.], [0., 1., 0.], 1)?;
    compare(&mut host, renderer, viewport, "insert", true)?;
    apply(
        &mut host,
        world,
        vec![Command::Delete {
            entity: EntityRef::Handle(inserted),
        }],
    )?;
    compare(&mut host, renderer, viewport, "delete", true)?;

    renderer.select_offscreen_target();
    move_top(&mut host, 47.)?;
    compare(&mut host, renderer, viewport, "rebind", false)?;
    let smaller = WorldViewport {
        width: 180,
        height: 210,
        ..viewport
    };
    host.set_root_output(root, smaller)?;
    move_top(&mut host, 56.)?;
    compare(&mut host, renderer, smaller, "resize", false)?;
    move_top(&mut host, 59.)?;
    compare(&mut host, renderer, smaller, "scaled", true)?;
    let publication = host.root_output(world).unwrap().2;
    assert!(
        renderer
            .draw(&host, root, publication, viewport, 0.)
            .is_err()
    );
    move_top(&mut host, 65.)?;
    compare(&mut host, renderer, smaller, "recovery", false)?;
    renderer.replace_device(&mut host, context.device()?)?;
    move_top(&mut host, 69.)?;
    compare(&mut host, renderer, smaller, "replacement", false)?;
    renderer.prepare(&mut host, None)?;
    renderer.unload_host(&mut host)?;
    Ok(())
}
