//! Focused native GLES shader, curve coverage, Surface cache target and RGBA
//! Surface frame oracle.

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[allow(dead_code)]
mod smoke;

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use ipp_render_gl::RenderDevice;
    use std::path::PathBuf;

    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 4 {
        return Err("usage: egl_surfaces <EGL-GLES-library-directory> <surface-assets-directory> <font-assets-directory> <evidence-directory>".into());
    }
    let library_dir = PathBuf::from(&args[0]);
    let assets = PathBuf::from(&args[1]);
    let fonts = PathBuf::from(&args[2]);
    let evidence = PathBuf::from(&args[3]);
    std::fs::create_dir_all(&evidence)?;

    const WIDTH: u32 = smoke::world::WIDTH;
    const HEIGHT: u32 = smoke::world::HEIGHT;
    let context = smoke::egl::Context::new(&library_dir, WIDTH, HEIGHT)?;
    let mut device = context.device()?;
    let path_program = device.create_program(
        include_str!(concat!(env!("OUT_DIR"), "/render/shaders/surface.vert")),
        include_str!(concat!(env!("OUT_DIR"), "/render/shaders/surface.frag")),
    )?;
    let bitmap_program = device.create_program(
        include_str!(concat!(
            env!("OUT_DIR"),
            "/render/shaders/surface_bitmap.vert"
        )),
        include_str!(concat!(
            env!("OUT_DIR"),
            "/render/shaders/surface_bitmap.frag"
        )),
    )?;
    use ipp_core::services::asset_management::formats::quadratic::{
        QuadraticContour, QuadraticSegment,
    };

    let quadratic = |control, to| QuadraticSegment::Quadratic {
        control,
        to,
    };
    // A ring: an outer counter-clockwise quadratic circle and an inner
    // clockwise one, packed through the production path atlas.
    let ring = [
        QuadraticContour {
            start: [0.65, 0.0],
            segments: vec![
                quadratic([0.65, 0.65], [0.0, 0.65]),
                quadratic([-0.65, 0.65], [-0.65, 0.0]),
                quadratic([-0.65, -0.65], [0.0, -0.65]),
                quadratic([0.65, -0.65], [0.65, 0.0]),
            ],
        },
        QuadraticContour {
            start: [0.28, 0.0],
            segments: vec![
                quadratic([0.28, -0.28], [0.0, -0.28]),
                quadratic([-0.28, -0.28], [-0.28, 0.0]),
                quadratic([-0.28, 0.28], [0.0, 0.28]),
                quadratic([0.28, 0.28], [0.28, 0.0]),
            ],
        },
    ];
    let ring_atlas =
        ipp_render_gl::pack_surface_paths([([-0.65, -0.65, 0.65, 0.65], ring.as_slice())]);
    let path = device.create_surface_path(&ring_atlas.texels)?;
    let texture = device.create_texture(1, 1, &[0, 255, 0, 128])?;
    let identity = [
        1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let clip = [-1.0, -1.0, 1.0, 1.0];
    device.begin_frame(WIDTH, HEIGHT, &[0.0, 0.0, 0.0, 1.0])?;
    device.draw_surface_path(
        &path_program,
        &path,
        &[-0.65, -0.65, 0.65, 0.65],
        ring_atlas.descriptors[0],
        &identity,
        &[0.0, 0.0, 1.0, 1.0],
        &clip,
        &[1.0, 0.0, 0.0, 1.0],
        0,
    )?;
    device.draw_surface_bitmap(
        &bitmap_program,
        &texture,
        &identity,
        &[0.75, -0.07, 0.14, 0.14],
        &clip,
        &[1.0; 4],
    )?;
    device.end_frame()?;
    let pixels = context.capture()?;
    let center = &pixels[((HEIGHT / 2 * WIDTH + WIDTH / 2) * 4) as usize..][..4];
    if center != [0, 0, 0, 255] {
        return Err(format!("quadratic counter failed to preserve its hole: {center:?}").into());
    }
    let ring = &pixels[((HEIGHT / 2 * WIDTH + WIDTH * 11 / 16) * 4) as usize..][..4];
    if ring[0] < 220 || ring[1] > 30 || ring[3] != 255 {
        return Err(format!("quadratic ring coverage mismatch: {ring:?}").into());
    }
    let bitmap = &pixels[((HEIGHT / 2 * WIDTH + WIDTH * 9 / 10) * 4) as usize..][..4];
    if bitmap[1] <= bitmap[0] || bitmap[3] != 255 {
        return Err(format!("straight-alpha bitmap mismatch: {bitmap:?}").into());
    }
    std::fs::write(evidence.join("surface-frame.rgba"), &pixels)?;
    std::fs::write(
        evidence.join("surface-frame.txt"),
        format!("center={center:?}\nbitmap={bitmap:?}\n"),
    )?;
    // Place a program with genuinely per-vertex flat data immediately after
    // an eligible bitmap. Both TRIANGLE_STRIP primitives must take the last
    // vertex (green), even though this uses the same Surface submission path.
    let flat_program = device.create_program(
        r#"#version 300 es
        flat out highp int v_id;
        void main() {
            v_id = gl_VertexID;
            vec2 corner = vec2(gl_VertexID & 1, gl_VertexID >> 1);
            gl_Position = vec4(corner * 2.0 - 1.0, 0.0, 1.0);
        }"#,
        r#"#version 300 es
        precision highp float;
        flat in highp int v_id;
        out vec4 o_color;
        void main() {
            o_color = v_id >= 2 ? vec4(0, 1, 0, 1) : vec4(1, 0, 0, 1);
        }"#,
    )?;
    device.begin_frame(WIDTH, HEIGHT, &[0.0, 0.0, 0.0, 1.0])?;
    for program in [&bitmap_program, &flat_program] {
        device.draw_surface_bitmap(
            program,
            &texture,
            &identity,
            &[0.75, -0.07, 0.14, 0.14],
            &clip,
            &[1.0; 4],
        )?;
    }
    device.end_frame()?;
    device.delete_program(flat_program);
    let flat = context.capture()?;
    for x in [WIDTH / 4, WIDTH * 3 / 4] {
        let offset = ((HEIGHT / 2 * WIDTH + x) * 4) as usize;
        if flat[offset..offset + 4] != [0, 255, 0, 255] {
            return Err("custom flat output lost the GLES last-vertex convention".into());
        }
    }
    std::fs::write(evidence.join("surface-provoking-vertex.rgba"), flat)?;

    // Raw font-unit lines: a line stores its end as its control point, which
    // must force a stable direct line intersection rather than a quadratic solve.
    let line = |to| QuadraticSegment::Line {
        to,
    };
    let slash_contour = [QuadraticContour {
        start: [82.0, -143.0],
        segments: vec![
            line([432.0, 823.0]),
            line([518.0, 823.0]),
            line([168.0, -143.0]),
            line([82.0, -143.0]),
        ],
    }];
    let slash_atlas = ipp_render_gl::pack_surface_paths([(
        [82.0, -143.0, 518.0, 823.0],
        slash_contour.as_slice(),
    )]);
    let slash = device.create_surface_path(&slash_atlas.texels)?;
    device.begin_frame(WIDTH, HEIGHT, &[0.0, 0.0, 0.0, 1.0])?;
    device.draw_surface_path(
        &path_program,
        &slash,
        &[82.0, -143.0, 518.0, 823.0],
        slash_atlas.descriptors[0],
        &identity,
        &[-0.300, -0.340, 0.001, 0.001],
        &clip,
        &[1.0, 0.0, 0.0, 1.0],
        0,
    )?;
    device.end_frame()?;
    let slash_pixels = context.capture()?;
    let stable_line = &slash_pixels[((67 * WIDTH + 140) * 4) as usize..][..4];
    if stable_line[0] < 220 || stable_line[1] > 30 || stable_line[2] > 30 {
        return Err(format!(
            "raw-font-unit line intersection became discontinuous: {stable_line:?}"
        )
        .into());
    }
    std::fs::write(evidence.join("surface-line-regression.rgba"), &slash_pixels)?;
    smoke::surface_cache_target::run(&context, &mut device, &evidence)?;
    smoke::error_checks::run(&context, &evidence)?;
    device.delete_surface_path(slash);
    device.delete_surface_path(path);
    device.delete_texture(texture);
    device.delete_program(path_program);
    device.delete_program(bitmap_program);
    let mut renderer = ipp_render_gl::RenderService::new(context.device()?)?;
    smoke::surfaces::run(
        &mut renderer,
        &assets,
        &fonts,
        || context.capture(),
        || context.device(),
        &evidence,
    )?;
    println!(
        "PASS: analytic shader plus Host/World providers, font, drawing and RGBA Surface frame"
    );
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn main() {
    eprintln!("The EGL Surface runner supports Linux or macOS; no graphics test was run.");
    std::process::exit(1);
}
