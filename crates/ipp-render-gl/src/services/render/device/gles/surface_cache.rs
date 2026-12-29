//! Native whole-Surface cache targets: one SRGB8_ALPHA8 colour texture and
//! framebuffer per cached Surface, repainted through the ordinary Surface draws
//! and composited as one premultiplied quad.
//!
//! Targets have no depth attachment. Repaint primitives are already clipped to
//! the content rectangle and compose in painter order with depth writes off, so
//! depth would never reject a fragment; without a depth buffer the enabled depth
//! test passes every fragment. Scene depth applies only when the image is
//! composited in the main pass.

use super::targets::GlesTarget;
use super::{GlesRenderDevice, GlesRenderProgram};
use crate::RenderError;
use crate::services::render::surface::texture_cache::SURFACE_CACHE_MAX_DIMENSION;
use std::ptr;

const TEXTURE_2D: u32 = 0x0DE1;
const FRAMEBUFFER: u32 = 0x8D40;
const FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
const COLOR_BUFFER_BIT: u32 = 0x0000_4000;

/// Blend mode tag in the submission cache for premultiplied composition.
const PREMULTIPLIED_BLEND: u8 = 4;

/// Context-owned premultiplied whole-Surface image and its framebuffer.
pub struct GlesSurfaceCacheTarget {
    texture: u32,
    ownership: u32,
    framebuffer: u32,
    depth: u32,
    width: u32,
    height: u32,
    active: [u32; 2],
}

/// State saved by `begin_surface_cache_target` and restored by its end.
pub(super) struct GlesSurfaceCacheBinding {
    framebuffer: u32,
    host: GlesTarget,
    surface_viewport: [f32; 2],
    pub(super) damage: Option<[u32; 4]>,
}

impl GlesRenderDevice {
    pub(super) fn surface_cache_dimension_limit(&self) -> u32 {
        self.max_texture_size
            .min(self.max_viewport[0].max(0) as u32)
            .min(self.max_viewport[1].max(0) as u32)
            .min(SURFACE_CACHE_MAX_DIMENSION)
    }

    fn validate_surface_cache_size(&self, width: u32, height: u32) -> Result<(), RenderError> {
        let limit = self.surface_cache_dimension_limit();
        if width == 0 || height == 0 || width > limit || height > limit {
            return Err(RenderError::RenderDevice(format!(
                "invalid Surface cache target size {width}x{height} (limit {limit})"
            )));
        }
        Ok(())
    }

    /// Specify level zero of the bound texture as empty SRGB8_ALPHA8 storage.
    ///
    /// # Safety
    ///
    /// The device context is current and `TEXTURE_2D` on the active unit names a
    /// texture this device owns. No pixel pointer is passed or retained.
    unsafe fn specify_surface_cache_storage(&self, width: u32, height: u32) {
        // SAFETY: Upheld by the caller; the null pixel pointer requests
        // uninitialized storage and GL reads no client memory.
        unsafe {
            self.gl.bind_buffer(0x88EC, 0); // PIXEL_UNPACK_BUFFER
            self.gl.tex_image(
                TEXTURE_2D,
                0,
                // SRGB8_ALPHA8, as the main linear target: blending stays linear
                // and sampling decodes before filtering.
                0x8C43,
                width as i32,
                height as i32,
                0,
                0x1908, // RGBA
                0x1401, // UNSIGNED_BYTE
                ptr::null(),
            );
        }
    }

    pub(super) fn create_surface_cache_target(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<GlesSurfaceCacheTarget, RenderError> {
        self.validate_surface_cache_size(width, height)?;
        self.submission.invalidate();
        let mut target = GlesSurfaceCacheTarget {
            texture: 0,
            ownership: 0,
            framebuffer: 0,
            depth: 0,
            width,
            height,
            active: [width, height],
        };

        let previous = self.current_target();

        // SAFETY: The current context writes new exclusively owned names into
        // locals. Storage uses no client pointer. The previous draw/read
        // framebuffers and viewport are borrowed host state, rebound unchanged
        // before returning, so no binding refers to a partial target.
        let complete = unsafe {
            self.gl.gen_textures(1, &mut target.texture);
            self.gl.gen_framebuffers(1, &mut target.framebuffer);
            self.gl.active_texture(0x84C0); // TEXTURE0
            self.gl.bind_texture(TEXTURE_2D, target.texture);
            self.gl.tex_parameter(TEXTURE_2D, 0x2801, 0x2601); // MIN_FILTER LINEAR
            self.gl.tex_parameter(TEXTURE_2D, 0x2800, 0x2601); // MAG_FILTER LINEAR
            self.gl.tex_parameter(TEXTURE_2D, 0x2802, 0x812F); // WRAP_S CLAMP_TO_EDGE
            self.gl.tex_parameter(TEXTURE_2D, 0x2803, 0x812F); // WRAP_T CLAMP_TO_EDGE
            self.gl.tex_parameter(TEXTURE_2D, 0x813C, 0); // BASE_LEVEL
            self.gl.tex_parameter(TEXTURE_2D, 0x813D, 0); // MAX_LEVEL
            self.specify_surface_cache_storage(width, height);
            self.gl.bind_texture(TEXTURE_2D, 0);
            self.bind_framebuffers(target.framebuffer, target.framebuffer);
            self.gl.framebuffer_texture(
                FRAMEBUFFER,
                0x8CE0, // COLOR_ATTACHMENT0
                TEXTURE_2D,
                target.texture,
                0,
            );
            let complete = self.gl.check_framebuffer(FRAMEBUFFER) == FRAMEBUFFER_COMPLETE;
            if complete {
                // Uninitialized storage must never be composited as an image.
                self.set_viewport([0, 0, width as i32, height as i32]);
                self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
                self.gl.clear(COLOR_BUFFER_BIT);
            }
            self.bind_framebuffers(previous.draw, previous.read);
            self.set_viewport(previous.viewport);
            complete && target.texture != 0 && target.framebuffer != 0
        };

        let checked = self.check();
        if !complete || checked.is_err() {
            self.delete_surface_cache_target(target);
            // Context loss stays distinguishable so the service reaches recovery.
            return Err(checked.err().unwrap_or_else(|| {
                RenderError::RenderDevice("Surface cache target allocation failed".into())
            }));
        }
        Ok(target)
    }

    pub(super) fn set_surface_cache_ownership(
        &mut self,
        target: &mut GlesSurfaceCacheTarget,
        enabled: bool,
    ) -> Result<(), RenderError> {
        if enabled == (target.ownership != 0) {
            return Ok(());
        }
        let previous = self.current_target();
        self.bind_framebuffers(target.framebuffer, target.framebuffer);
        // SAFETY: All names belong exclusively to this current context. Storage
        // uses no CPU pointer; the borrowed target binding is restored below.
        let complete = unsafe {
            if enabled {
                self.gl.gen_textures(1, &mut target.ownership);
                self.gl.active_texture(0x84C0);
                self.gl.bind_texture(TEXTURE_2D, target.ownership);
                self.gl.tex_image(
                    TEXTURE_2D,
                    0,
                    0x8058,
                    target.width as i32,
                    target.height as i32,
                    0,
                    0x1908,
                    0x1401,
                    ptr::null(),
                );
                self.gl.tex_parameter(TEXTURE_2D, 0x2801, 0x2600);
                self.gl.tex_parameter(TEXTURE_2D, 0x2800, 0x2600);
                self.gl.tex_parameter(TEXTURE_2D, 0x2802, 0x812F);
                self.gl.tex_parameter(TEXTURE_2D, 0x2803, 0x812F);
                self.gl.bind_texture(TEXTURE_2D, 0);
            }
            self.gl.framebuffer_texture(
                FRAMEBUFFER,
                0x8CE1,
                TEXTURE_2D,
                if enabled {
                    target.ownership
                } else {
                    0
                },
                0,
            );
            let buffers = [0x8CE0, 0x8CE1];
            self.gl.draw_buffers(
                if enabled {
                    2
                } else {
                    1
                },
                buffers.as_ptr(),
            );
            if !enabled {
                self.gl.delete_textures(1, &target.ownership);
                target.ownership = 0;
            }
            self.gl.check_framebuffer(FRAMEBUFFER) == FRAMEBUFFER_COMPLETE
        };
        self.restore_target(previous);
        self.check()?;
        if !complete || (enabled && target.ownership == 0) {
            return Err(RenderError::UnavailableOutput);
        }
        Ok(())
    }

    fn bind_surface_cutout(&self, program: &GlesRenderProgram, target: &GlesSurfaceCacheTarget) {
        let owner = if target.ownership == 0 {
            0
        } else {
            self.submission.surface_cutout.get()
        };
        self.program_float(
            program,
            self.surface_location(program, c"u_cutout_owner"),
            owner as f32,
        );
        self.program_int(
            program,
            self.surface_location(program, c"u_surface_ownership"),
            2,
        );
        // SAFETY: The sampled texture is live and context-owned; GL keeps a name,
        // not a Rust borrow. Unit zero is restored for ordinary image sampling.
        unsafe {
            self.gl.active_texture(0x84C2);
            self.gl.bind_sampler(2, 0);
            self.gl.bind_texture(
                TEXTURE_2D,
                if target.ownership == 0 {
                    target.texture
                } else {
                    target.ownership
                },
            );
            self.gl.active_texture(0x84C0);
        }
    }

    pub(super) fn resize_surface_cache_target(
        &mut self,
        target: &mut GlesSurfaceCacheTarget,
        width: u32,
        height: u32,
    ) -> Result<(), RenderError> {
        self.validate_surface_cache_size(width, height)?;
        if self
            .surface_cache_target
            .as_ref()
            .is_some_and(|bound| bound.framebuffer == target.framebuffer)
        {
            return Err(RenderError::RenderDevice(
                "cannot resize the bound Surface cache target".into(),
            ));
        }

        // SAFETY: The current context owns the texture. Respecifying level zero
        // keeps the framebuffer attachment and passes no client pointer; the
        // texture is unbound again before any other texture use.
        unsafe {
            self.gl.active_texture(0x84C0);
            self.gl.bind_texture(TEXTURE_2D, target.texture);
            self.specify_surface_cache_storage(width, height);
            self.gl.bind_texture(TEXTURE_2D, 0);
            if target.depth != 0 {
                self.gl.bind_renderbuffer(0x8D41, target.depth);
                self.gl
                    .renderbuffer_storage(0x8D41, 0x81A6, width as i32, height as i32);
                self.gl.bind_renderbuffer(0x8D41, 0);
            }
        }

        // Dimensions describe the storage only after GL accepted it.
        self.check()?;
        target.width = width;
        target.height = height;
        target.active = [width, height];
        if target.ownership != 0 {
            self.set_surface_cache_ownership(target, false)?;
            self.set_surface_cache_ownership(target, true)?;
        }
        Ok(())
    }

    pub(super) fn set_surface_cache_target_active_size(
        &mut self,
        target: &mut GlesSurfaceCacheTarget,
        width: u32,
        height: u32,
    ) -> Result<(), RenderError> {
        if width == 0 || height == 0 || width > target.width || height > target.height {
            return Err(RenderError::RenderDevice(
                "active Surface image exceeds capacity".into(),
            ));
        }
        target.active = [width, height];
        Ok(())
    }

    pub(super) fn begin_camera_target(
        &mut self,
        target: &mut GlesSurfaceCacheTarget,
        clear: &[f32; 4],
    ) -> Result<(), RenderError> {
        self.begin_surface_cache_target(target)?;
        self.set_depth_mask(true);
        // SAFETY: This current context exclusively owns the bound target and its
        // depth attachment. No CPU pointer is retained; deletion owns both handles.
        let complete = unsafe {
            if target.depth == 0 {
                self.gl.gen_renderbuffers(1, &mut target.depth);
                self.gl.bind_renderbuffer(0x8D41, target.depth);
                self.gl.renderbuffer_storage(
                    0x8D41,
                    0x81A6,
                    target.width as i32,
                    target.height as i32,
                );
                self.gl
                    .framebuffer_renderbuffer(FRAMEBUFFER, 0x8D00, 0x8D41, target.depth);
            }
            self.gl.enable(0x0B71);
            self.gl.enable(0x0B44);
            self.gl.disable(0x0BE2);
            self.gl.disable(0x0BD0);
            self.gl.disable(0x8037);
            self.gl.disable(0x809E);
            self.gl.disable(0x80A0);
            self.gl.disable(0x8C89);
            self.gl.depth_func(0x0201);
            self.gl.front_face(0x0901);
            self.gl.cull_face(0x0405);
            self.gl.clear_color(clear[0], clear[1], clear[2], clear[3]);
            self.gl.clear_depth(1.0);
            self.gl.clear(COLOR_BUFFER_BIT | 0x00000100);
            target.depth != 0 && self.gl.check_framebuffer(FRAMEBUFFER) == FRAMEBUFFER_COMPLETE
        };
        let result = self.check().and_then(|()| {
            if complete {
                Ok(())
            } else {
                Err(RenderError::RenderDevice(
                    "Camera depth target unavailable".into(),
                ))
            }
        });
        if result.is_err() {
            self.restore_surface_cache_binding();
        }
        result
    }

    pub(super) fn begin_surface_cache_target(
        &mut self,
        target: &GlesSurfaceCacheTarget,
    ) -> Result<(), RenderError> {
        self.begin_surface_cache_region(target, None)
    }

    pub(super) fn restore_surface_scissor(&self) {
        // SAFETY: Scalar context state only. The stored rectangle belongs to the
        // current image pass and never references client memory.
        unsafe {
            if let Some(rect) = self
                .surface_cache_target
                .as_ref()
                .map_or(self.root_scissor, |target| target.damage)
            {
                self.gl.enable(0x0C11);
                self.gl.scissor(
                    rect[0] as i32,
                    rect[1] as i32,
                    rect[2] as i32,
                    rect[3] as i32,
                );
            } else {
                self.gl.disable(0x0C11);
            }
        }
    }

    pub(super) fn begin_surface_cache_region(
        &mut self,
        target: &GlesSurfaceCacheTarget,
        damage: Option<[u32; 4]>,
    ) -> Result<(), RenderError> {
        if self.surface_cache_target.is_some() {
            return Err(RenderError::RenderDevice(
                "Surface cache targets cannot nest".into(),
            ));
        }
        if self.glyph_atlas_target.is_some() {
            return Err(RenderError::RenderDevice(
                "Surface cache target inside glyph atlas population".into(),
            ));
        }
        self.submission.invalidate();

        // The host target is known without a synchronous query once this device
        // has set it; otherwise it is read once for the frame.
        self.surface_cache_target = Some(GlesSurfaceCacheBinding {
            framebuffer: target.framebuffer,
            host: self.current_target(),
            surface_viewport: self.surface_viewport,
            damage,
        });

        // Box, path and glyph antialiasing now sizes pixels from the target.
        self.surface_viewport = target.active.map(|v| v as f32);

        // The target's framebuffer is live and owned by this context; end
        // restores the saved host bindings.
        self.bind_framebuffers(target.framebuffer, target.framebuffer);
        self.set_viewport([0, 0, target.active[0] as i32, target.active[1] as i32]);
        self.set_depth_mask(false);
        self.restore_surface_scissor();
        // SAFETY: Scalar context state in the current context only.
        unsafe {
            self.gl.disable(0x0B90); // STENCIL_TEST
            self.gl.disable(0x0BD0); // DITHER: ownership IDs must remain exact.
            self.gl.color_mask(1, 1, 1, 1);
            self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
            self.gl.clear(COLOR_BUFFER_BIT);
        }

        // The end of the repaint checks the whole pass.
        if let Err(error) = self.check_draw() {
            self.restore_surface_cache_binding();
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn end_surface_cache_target(&mut self) -> Result<(), RenderError> {
        self.restore_provoking_vertex();
        self.restore_surface_cache_binding();

        // A failed repaint must never be kept as a complete image.
        self.check()
    }

    /// Rebind the host target, viewport and depth mask saved by begin, if any.
    fn restore_surface_cache_binding(&mut self) {
        let Some(binding) = self.surface_cache_target.take() else {
            return;
        };

        // Repaint draws changed blending and depth writes behind the submission
        // cache; the next draw reapplies its state.
        self.submission.invalidate();
        self.surface_viewport = binding.surface_viewport;

        // Rebinds borrowed host handles and state saved at begin in this same
        // current context; the device takes no ownership of them.
        self.restore_target(binding.host);
        self.restore_surface_scissor();
    }

    pub(super) fn draw_surface_cache(
        &mut self,
        program: &GlesRenderProgram,
        target: &GlesSurfaceCacheTarget,
        mvp: &[f32; 16],
        size: &[f32; 2],
        clip: &[f32; 4],
        opacity: f32,
    ) -> Result<(), RenderError> {
        if self
            .surface_cache_target
            .as_ref()
            .is_some_and(|bound| bound.framebuffer == target.framebuffer)
        {
            return Err(RenderError::RenderDevice(
                "cannot sample the bound Surface cache target".into(),
            ));
        }
        if !(size[0] > 0.0 && size[1] > 0.0 && size[0].is_finite() && size[1].is_finite()) {
            return Err(RenderError::RenderDevice(
                "invalid Surface cache composite size".into(),
            ));
        }
        if self.surface_quad_vao == 0 {
            // SAFETY: GL writes one new name owned by this current context.
            unsafe { self.gl.gen_vertex_arrays(1, &mut self.surface_quad_vao) };
            if self.surface_quad_vao == 0 {
                return Err(RenderError::RenderDevice(
                    "surface quad allocation failed".into(),
                ));
            }
        }

        let rectangle = [0.0, 0.0, size[0], size[1]];
        let premultiplied =
            self.submission.blend.replace(Some(PREMULTIPLIED_BLEND)) != Some(PREMULTIPLIED_BLEND);
        if premultiplied {
            // Opacity was applied once while painting; the image's colour is
            // already multiplied by its coverage alpha.
            // SAFETY: Scalar blend state in the current context.
            unsafe {
                self.gl.enable(0x0BE2); // BLEND
                self.gl.blend_equation(0x8006); // FUNC_ADD
                self.gl.blend_func(1, 0x0303, 1, 0x0303); // ONE, ONE_MINUS_SRC_ALPHA
            }
            self.set_depth_mask(false);
        }
        self.use_surface_program(program);
        self.bind_surface_cutout(program, target);
        let location = |name| self.surface_location(program, name);
        self.program_mat4(program, program.mvp, mvp);
        self.program_vec4(program, location(c"u_placement"), &rectangle);
        self.program_vec4(program, location(c"u_clip"), clip);
        self.program_float(program, location(c"u_opacity"), opacity);
        self.program_vec4(
            program,
            location(c"u_image_area"),
            &[
                target.active[0] as f32,
                target.active[1] as f32,
                target.width as f32,
                target.height as f32,
            ],
        );
        self.program_int(program, location(c"u_surface_cache"), 0);
        self.bind_vertex_array(self.surface_quad_vao);

        // SAFETY: The texture and attribute-less VAO are live names of this
        // current context, borrowed through the draw; corners derive from
        // gl_VertexID, so no buffer or client pointer is read. The image is
        // unbound again so a later repaint of it never samples its own target.
        unsafe {
            self.gl.active_texture(0x84C0);
            self.gl.bind_sampler(0, 0);
            self.gl.bind_texture(TEXTURE_2D, target.texture);
            self.gl.draw_arrays(0x0005, 0, 4); // TRIANGLE_STRIP
            self.gl.bind_texture(TEXTURE_2D, 0);
        }

        // Composites are routine draws; the frame end reports their errors.
        self.check_draw()
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_surface_image_mesh(
        &mut self,
        program: &GlesRenderProgram,
        target: &GlesSurfaceCacheTarget,
        mesh: &super::GlesRenderMesh,
        mvp: &[f32; 16],
        size: &[f32; 2],
        clip: &[f32; 4],
        opacity: f32,
        flip_image: bool,
        indices: &[[u32; 2]],
    ) -> Result<u32, RenderError> {
        if self
            .surface_cache_target
            .as_ref()
            .is_some_and(|bound| bound.framebuffer == target.framebuffer)
            || indices.iter().any(|range| {
                range[0]
                    .checked_add(range[1])
                    .is_none_or(|end| end > mesh.indices as u32)
                    || !range[0].is_multiple_of(3)
                    || !range[1].is_multiple_of(3)
            })
        {
            return Err(RenderError::RenderDevice(
                "invalid Surface image mesh draw".into(),
            ));
        }
        if self.submission.blend.replace(Some(PREMULTIPLIED_BLEND)) != Some(PREMULTIPLIED_BLEND) {
            // SAFETY: Scalar blend state belongs to this current context.
            unsafe {
                self.gl.enable(0x0BE2);
                self.gl.blend_equation(0x8006);
                self.gl.blend_func(1, 0x0303, 1, 0x0303);
            }
        }
        self.set_depth_mask(false);
        self.use_surface_program(program);
        self.bind_surface_cutout(program, target);
        self.program_mat4(program, program.mvp, mvp);
        self.program_vec4(
            program,
            self.surface_location(program, c"u_placement"),
            &[0.0, 0.0, size[0], size[1]],
        );
        self.program_vec4(program, self.surface_location(program, c"u_clip"), clip);
        self.program_float(
            program,
            self.surface_location(program, c"u_opacity"),
            opacity,
        );
        self.program_int(
            program,
            self.surface_location(program, c"u_image_flip"),
            i32::from(flip_image),
        );
        self.program_vec4(
            program,
            self.surface_location(program, c"u_image_area"),
            &[
                target.active[0] as f32,
                target.active[1] as f32,
                target.width as f32,
                target.height as f32,
            ],
        );
        self.program_int(
            program,
            self.surface_location(program, c"u_surface_cache"),
            0,
        );
        self.bind_vertex_array(mesh.vao);
        // SAFETY: Texture, VAO and index storage are live exclusive context-owned
        // resources. The checked range names GPU index offsets, not CPU memory;
        // GL retains no Rust borrow. The image is unbound before a later repaint.
        unsafe {
            self.gl.active_texture(0x84C0);
            self.gl.bind_sampler(0, 0);
            self.gl.bind_texture(TEXTURE_2D, target.texture);
            for range in indices {
                self.gl.draw_elements(
                    0x0004,
                    range[1] as i32,
                    0x1403,
                    (range[0] as usize * 2) as *const std::ffi::c_void,
                );
            }
            self.gl.bind_texture(TEXTURE_2D, 0);
        }
        self.check_draw()?;
        Ok(indices.len() as u32)
    }

    pub(super) fn delete_surface_cache_target(&mut self, target: GlesSurfaceCacheTarget) {
        // Deleting the bound framebuffer would silently rebind framebuffer zero;
        // restore the saved host target first.
        if self
            .surface_cache_target
            .as_ref()
            .is_some_and(|bound| bound.framebuffer == target.framebuffer)
        {
            self.restore_surface_cache_binding();
        }

        self.forget_framebuffer(target.framebuffer);

        // SAFETY: Consumes names exclusively owned by this target once. GL defers
        // releasing storage still referenced by queued draws, ignores zero names
        // and tolerates names invalidated by context loss.
        unsafe {
            if target.framebuffer != 0 {
                self.gl.delete_framebuffers(1, &target.framebuffer);
                self.gl.delete_renderbuffers(1, &target.depth);
            }
            if target.texture != 0 {
                self.gl.delete_textures(1, &target.texture);
                self.gl.delete_textures(1, &target.ownership);
            }
        }
    }
}
