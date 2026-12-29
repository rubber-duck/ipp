use super::super::retained_records::gui_record_layout;
use super::{ARRAY_BUFFER, DYNAMIC_DRAW, FLOAT, TRIANGLES};
use super::{GlesRenderDevice, GlesRenderProgram, GlesSurfacePath};
use crate::RenderError;
use crate::services::render::assets::paths::{
    BAND_HEADER_TEXELS, SurfaceBandTexels, SurfaceCurveTexels, SurfacePathTexels,
};
use crate::services::render::retained::records::GUI_RECORD_VERTICES;
use std::{ffi::c_void, ptr};

/// Texture format and borrowed data of one packed path texel upload.
struct TexelUpload {
    pointer: *const c_void,
    texel_bytes: usize,
    internal_format: i32,
    format: u32,
    kind: u32,
}

/// Width and rows for `texels` texels in a texture no larger than `limit` on
/// either side, balancing rows so padding stays below one texel per row.
fn texel_rows(texels: usize, limit: usize) -> Option<(usize, usize)> {
    if texels == 0 || limit == 0 {
        return None;
    }
    let rows = texels.div_ceil(limit);
    (rows <= limit).then(|| (texels.div_ceil(rows), rows))
}

impl GlesRenderDevice {
    pub(super) fn surface_location(
        &self,
        program: &GlesRenderProgram,
        name: &'static std::ffi::CStr,
    ) -> i32 {
        let key = name.to_str().expect("static uniform name is UTF-8");
        if let Some(location) = program.parameter_locations.borrow().get(key) {
            return *location;
        }
        // SAFETY: The program is live and GL borrows this static name only for the call.
        let location = unsafe { self.gl.uniform_location(program.id, name.as_ptr()) };
        program
            .parameter_locations
            .borrow_mut()
            .insert(key.to_owned(), location);
        location
    }

    /// Point every attribute of `kind`'s record layout at record `first` of the bound
    /// array buffer, advancing once per instance.
    ///
    /// # Safety
    ///
    /// The device context is current with the destination vertex array and its array
    /// buffer bound, so each offset addresses that buffer rather than client memory.
    unsafe fn point_retained_attributes(&self, kind: super::GuiRecordKind, first: usize) {
        let (stride, attributes) = gui_record_layout(kind);
        let base = first * stride as usize;
        for attribute in attributes {
            // SAFETY: The caller binds the destination vertex array and buffer in the
            // current context; GL copies these scalar arguments during the call.
            unsafe {
                self.gl.enable_attrib(attribute.location);
                self.gl.attrib_pointer(
                    attribute.location,
                    attribute.components as i32,
                    FLOAT,
                    0,
                    stride as i32,
                    ptr::without_provenance(base + attribute.offset as usize),
                );
                self.gl.attrib_divisor(attribute.location, 1);
            }
        }
    }

    pub(super) fn create_surface_path(
        &mut self,
        texels: &SurfacePathTexels,
    ) -> Result<GlesSurfacePath, RenderError> {
        let limit = self.max_texture_size as usize;
        let curve_count = texels.curves.len();
        let band_count = texels.bands.len();
        let (Some((width, height)), Some((band_width, band_height))) = (
            texel_rows(curve_count, limit),
            texel_rows(band_count, limit),
        ) else {
            return Err(RenderError::RenderDevice(
                "surface path exceeds device limits".into(),
            ));
        };
        let mut path = GlesSurfacePath {
            texture: 0,
            band_texture: 0,
            vao: 0,
            curve_texels: curve_count as u32,
            curve_scale: texels.curve_scale,
            texture_width: width as i32,
            texture_height: height,
            curve_kind: 0,
            band_count: band_count as u32,
            band_width: band_width as i32,
            band_height,
            band_kind: 0,
        };
        let curves = match &texels.curves {
            SurfaceCurveTexels::Int16(values) => TexelUpload {
                pointer: values.as_ptr().cast(),
                texel_bytes: 8,
                internal_format: 0x8D88, // RGBA16I
                format: 0x8D99,          // RGBA_INTEGER
                kind: 0x1402,            // SHORT
            },
            SurfaceCurveTexels::Int32(values) => TexelUpload {
                pointer: values.as_ptr().cast(),
                texel_bytes: 16,
                internal_format: 0x8D82, // RGBA32I
                format: 0x8D99,          // RGBA_INTEGER
                kind: 0x1404,            // INT
            },
        };
        let bands = match &texels.bands {
            SurfaceBandTexels::Uint16(values) => TexelUpload {
                pointer: values.as_ptr().cast(),
                texel_bytes: 2,
                internal_format: 0x8234, // R16UI
                format: 0x8D94,          // RED_INTEGER
                kind: 0x1403,            // UNSIGNED_SHORT
            },
            SurfaceBandTexels::Uint32(values) => TexelUpload {
                pointer: values.as_ptr().cast(),
                texel_bytes: 4,
                internal_format: 0x8236, // R32UI
                format: 0x8D94,          // RED_INTEGER
                kind: 0x1405,            // UNSIGNED_INT
            },
        };
        path.curve_kind = curves.kind;
        path.band_kind = bands.kind;

        // SAFETY: GL writes exclusive names and synchronously copies from the
        // borrowed texel slices, which outlive the calls. No CPU pointer survives.
        unsafe {
            self.gl.gen_textures(1, &mut path.texture);
            self.gl.gen_textures(1, &mut path.band_texture);
            self.gl.gen_vertex_arrays(1, &mut path.vao);
            if path.texture == 0 || path.band_texture == 0 || path.vao == 0 {
                self.delete_surface_path(path);
                return Err(RenderError::RenderDevice(
                    "surface path allocation failed".into(),
                ));
            }
            self.gl.active_texture(0x84C0);
            self.gl.bind_buffer(0x88EC, 0);
            self.gl.pixel_store(0x0CF5, 1);
            self.gl.bind_texture(0x0DE1, path.texture);
            self.upload_path_texels(&curves, curve_count, width, height, true);
            self.gl.bind_texture(0x0DE1, path.band_texture);
            self.upload_path_texels(&bands, band_count, band_width, band_height, true);
            self.gl.bind_texture(0x0DE1, 0);
        }
        if let Err(error) = self.check() {
            self.delete_surface_path(path);
            return Err(error);
        }
        Ok(path)
    }

    pub(super) fn update_surface_path(
        &mut self,
        path: &mut GlesSurfacePath,
        texels: &SurfacePathTexels,
    ) -> Result<bool, RenderError> {
        let limit = self.max_texture_size as usize;
        let curve_count = texels.curves.len();
        let band_count = texels.bands.len();
        let curves = match &texels.curves {
            SurfaceCurveTexels::Int16(values) => TexelUpload {
                pointer: values.as_ptr().cast(),
                texel_bytes: 8,
                internal_format: 0x8D88, // RGBA16I
                format: 0x8D99,          // RGBA_INTEGER
                kind: 0x1402,            // SHORT
            },
            SurfaceCurveTexels::Int32(values) => TexelUpload {
                pointer: values.as_ptr().cast(),
                texel_bytes: 16,
                internal_format: 0x8D82, // RGBA32I
                format: 0x8D99,          // RGBA_INTEGER
                kind: 0x1404,            // INT
            },
        };
        let bands = match &texels.bands {
            SurfaceBandTexels::Uint16(values) => TexelUpload {
                pointer: values.as_ptr().cast(),
                texel_bytes: 2,
                internal_format: 0x8234, // R16UI
                format: 0x8D94,          // RED_INTEGER
                kind: 0x1403,            // UNSIGNED_SHORT
            },
            SurfaceBandTexels::Uint32(values) => TexelUpload {
                pointer: values.as_ptr().cast(),
                texel_bytes: 4,
                internal_format: 0x8236, // R32UI
                format: 0x8D94,          // RED_INTEGER
                kind: 0x1405,            // UNSIGNED_INT
            },
        };
        let keep_curves = path.curve_kind == curves.kind
            && curve_count <= path.texture_width as usize * path.texture_height;
        let keep_bands = path.band_kind == bands.kind
            && band_count <= path.band_width as usize * path.band_height;
        let reserve = |count: usize| {
            texel_rows(
                count
                    .checked_next_power_of_two()
                    .unwrap_or(usize::MAX)
                    .min(limit * limit),
                limit,
            )
            .filter(|(w, h)| w * h >= count)
        };
        let (width, height) = if keep_curves {
            (path.texture_width as usize, path.texture_height)
        } else {
            reserve(curve_count).ok_or(RenderError::UnavailableOutput)?
        };
        let (band_width, band_height) = if keep_bands {
            (path.band_width as usize, path.band_height)
        } else {
            reserve(band_count).ok_or(RenderError::UnavailableOutput)?
        };
        // SAFETY: This path exclusively owns both textures. GL copies live slices
        // synchronously and orders replacement after queued draws; no CPU borrow
        // survives. On failure the caller drops this unusable path.
        unsafe {
            self.gl.active_texture(0x84C0);
            self.gl.bind_buffer(0x88EC, 0);
            self.gl.pixel_store(0x0CF5, 1);
            self.gl.bind_texture(0x0DE1, path.texture);
            self.upload_path_texels(&curves, curve_count, width, height, !keep_curves);
            self.gl.bind_texture(0x0DE1, path.band_texture);
            self.upload_path_texels(&bands, band_count, band_width, band_height, !keep_bands);
            self.gl.bind_texture(0x0DE1, 0);
        }
        self.check()?;
        path.curve_texels = curve_count as u32;
        path.curve_scale = texels.curve_scale;
        path.texture_width = width as i32;
        path.texture_height = height;
        path.curve_kind = curves.kind;
        path.band_count = band_count as u32;
        path.band_width = band_width as i32;
        path.band_height = band_height;
        path.band_kind = bands.kind;
        Ok(true)
    }

    /// Allocate the bound texture as `width` x `height` nearest-sampled texels and
    /// copy `count` tightly packed texels into it in row order, leaving the unused
    /// end of the last row undefined.
    ///
    /// # Safety
    ///
    /// The device context is current with the destination bound to `TEXTURE_2D`,
    /// no pixel unpack buffer bound, an unpack alignment of one, and `upload`
    /// pointing at `count` live texels.
    unsafe fn upload_path_texels(
        &self,
        upload: &TexelUpload,
        count: usize,
        width: usize,
        height: usize,
        allocate: bool,
    ) {
        let full_rows = count / width;
        let remainder = count % width;

        // SAFETY: Upheld by the caller; each copy reads inside the `count` texels.
        unsafe {
            if allocate {
                self.gl.tex_parameter(0x0DE1, 0x2801, 0x2600);
                self.gl.tex_parameter(0x0DE1, 0x2800, 0x2600);
                self.gl.tex_parameter(0x0DE1, 0x2802, 0x812F);
                self.gl.tex_parameter(0x0DE1, 0x2803, 0x812F);
                self.gl.tex_image(
                    0x0DE1,
                    0,
                    upload.internal_format,
                    width as i32,
                    height as i32,
                    0,
                    upload.format,
                    upload.kind,
                    ptr::null(),
                );
            }
            if full_rows > 0 {
                self.gl.tex_sub_image(
                    0x0DE1,
                    0,
                    0,
                    0,
                    width as i32,
                    full_rows as i32,
                    upload.format,
                    upload.kind,
                    upload.pointer,
                );
            }
            if remainder > 0 {
                self.gl.tex_sub_image(
                    0x0DE1,
                    0,
                    0,
                    full_rows as i32,
                    remainder as i32,
                    1,
                    upload.format,
                    upload.kind,
                    upload
                        .pointer
                        .cast::<u8>()
                        .add(full_rows * width * upload.texel_bytes)
                        .cast(),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_surface_path(
        &mut self,
        program: &GlesRenderProgram,
        path: &GlesSurfacePath,
        bounds: &[f32; 4],
        descriptor: super::SurfacePathDescriptor,
        mvp: &[f32; 16],
        placement: &[f32; 4],
        clip: &[f32; 4],
        color: &[f32; 4],
        fill_rule: u32,
    ) -> Result<(), RenderError> {
        if descriptor.curve_range[1] == 0
            || descriptor.curve_range[0].saturating_add(descriptor.curve_range[1])
                > path.curve_texels
            || descriptor.band_offset.saturating_add(BAND_HEADER_TEXELS) > path.band_count
        {
            return Err(RenderError::RenderDevice(
                "invalid surface curve range".into(),
            ));
        }
        self.alpha_blend(true)?;
        self.use_surface_program(program);
        let location = |name| self.surface_location(program, name);
        self.program_mat4(program, program.mvp, mvp);
        self.program_vec4(program, location(c"u_bounds"), bounds);
        self.program_vec4(program, location(c"u_placement"), placement);
        self.program_vec4(program, location(c"u_clip"), clip);
        self.program_vec4(program, location(c"u_color"), color);
        self.program_int(program, location(c"u_curves"), 0);
        self.program_float(program, location(c"u_curve_scale"), path.curve_scale);
        self.program_int(program, location(c"u_fill_rule"), fill_rule as i32);
        self.program_int(
            program,
            location(c"u_curve_start"),
            descriptor.curve_range[0] as i32,
        );
        self.program_int(program, location(c"u_curve_width"), path.texture_width);
        self.program_int(program, location(c"u_bands"), 1);
        self.program_int(
            program,
            location(c"u_band_offset"),
            descriptor.band_offset as i32,
        );
        self.program_int(program, location(c"u_band_width"), path.band_width);
        let viewport = [self.surface_viewport[0], self.surface_viewport[1], 0.0, 0.0];
        self.program_vec4(program, location(c"u_viewport"), &viewport);
        self.bind_vertex_array(path.vao);
        // SAFETY: Textures and the attribute-less VAO are owned by this current
        // context and stay bound only for the draw; no client pointer is read.
        unsafe {
            self.bind_path_textures(path);
            self.gl.draw_arrays(0x0005, 0, 4); // TRIANGLE_STRIP
            self.release_band_texture();
        }
        self.check_draw()
    }

    /// Bind a path's curve texture to unit 0 and its band texture to unit 1.
    ///
    /// # Safety
    ///
    /// The device context is current and `path` owns live textures in it.
    unsafe fn bind_path_textures(&self, path: &GlesSurfacePath) {
        // SAFETY: Upheld by the caller; binding copies scalar names only.
        unsafe {
            self.gl.active_texture(0x84C0);
            self.gl.bind_texture(0x0DE1, path.texture);
            self.gl.active_texture(0x84C1);
            self.gl.bind_texture(0x0DE1, path.band_texture);
        }
    }

    /// Unbind unit 1 after a path draw and select unit 0 again. Unit 1 also
    /// holds the shadow map, so its binding cache is cleared.
    ///
    /// # Safety
    ///
    /// The device context is current with texture unit 1 active.
    unsafe fn release_band_texture(&self) {
        // SAFETY: Upheld by the caller; unbinding copies scalar names only.
        unsafe {
            self.gl.bind_texture(0x0DE1, 0);
            self.gl.active_texture(0x84C0);
        }
        self.submission.shadow_texture.set(None);
    }

    pub(super) fn delete_surface_path(&mut self, path: GlesSurfacePath) {
        // A deleted bound VAO rebinds zero and GL may reuse its name.
        self.submission.invalidate();

        // SAFETY: Consumes exclusive context handles; zero is accepted by GL.
        unsafe {
            self.gl.delete_textures(1, &path.texture);
            self.gl.delete_textures(1, &path.band_texture);
            self.gl.delete_vertex_arrays(1, &path.vao);
        }
    }

    /// Validate descriptors of `instances` against `path` and pack them.
    fn pack_surface_instances(
        &mut self,
        path: &GlesSurfacePath,
        instances: &[super::SurfacePathInstance],
    ) -> Result<i32, RenderError> {
        if !super::super::surface_instances::surface_instances_exact(instances) {
            return Err(RenderError::RenderDevice(
                "surface instance atlas exceeds exact descriptor limits".into(),
            ));
        }
        if instances.iter().any(|instance| {
            instance.descriptor.curve_range[1] == 0
                || instance.descriptor.curve_range[0]
                    .saturating_add(instance.descriptor.curve_range[1])
                    > path.curve_texels
                || instance
                    .descriptor
                    .band_offset
                    .saturating_add(BAND_HEADER_TEXELS)
                    > path.band_count
        }) {
            return Err(RenderError::RenderDevice(
                "invalid surface instance range".into(),
            ));
        }

        let count = i32::try_from(instances.len())
            .map_err(|_| RenderError::RenderDevice("too many surface instances".into()))?;
        super::super::surface_instances::pack_surface_instances(
            instances,
            &mut self.surface_instance_scratch,
        );
        Ok(count)
    }

    pub(super) fn create_surface_instances(
        &mut self,
        path: &GlesSurfacePath,
        instances: &[super::SurfacePathInstance],
    ) -> Result<super::GlesSurfaceInstances, RenderError> {
        self.submission.invalidate();
        let count = self.pack_surface_instances(path, instances)?;
        let bytes = std::mem::size_of_val(self.surface_instance_scratch.as_slice());
        let mut vao = 0;
        let mut vbo = 0;

        // SAFETY: GL allocates exclusive handles for the current context and copies the
        // packed instance slice synchronously. Attribute pointers are byte offsets into
        // the newly bound buffer; the instanced shader reads no per-vertex attributes.
        unsafe {
            self.gl.gen_vertex_arrays(1, &mut vao);
            self.gl.gen_buffers(1, &mut vbo);
            if vao == 0 || vbo == 0 {
                if vao != 0 {
                    self.gl.delete_vertex_arrays(1, &vao);
                }
                if vbo != 0 {
                    self.gl.delete_buffers(1, &vbo);
                }
                return Err(RenderError::RenderDevice(
                    "surface instance allocation failed".into(),
                ));
            }
            self.bind_vertex_array(vao);
            self.gl.bind_buffer(super::ARRAY_BUFFER, vbo);
            self.gl.buffer_data(
                super::ARRAY_BUFFER,
                bytes as isize,
                self.surface_instance_scratch.as_ptr().cast(),
                super::STATIC_DRAW,
            );
            for slot in 0..4u32 {
                self.gl.enable_attrib(slot);
                self.gl.attrib_pointer(
                    slot,
                    4,
                    super::FLOAT,
                    0,
                    64,
                    (slot as usize * 16) as *const _,
                );
                self.gl.attrib_divisor(slot, 1);
            }
            self.bind_vertex_array(0);
            self.gl.bind_buffer(super::ARRAY_BUFFER, 0);
        }

        let stream = super::GlesSurfaceInstances {
            vao,
            vbo,
            count,
        };
        if let Err(error) = self.check() {
            self.delete_surface_instances(stream);
            return Err(error);
        }

        Ok(stream)
    }

    pub(super) fn update_surface_instances(
        &mut self,
        stream: &mut super::GlesSurfaceInstances,
        path: &GlesSurfacePath,
        instances: &[super::SurfacePathInstance],
    ) -> Result<(), RenderError> {
        let count = self.pack_surface_instances(path, instances)?;
        let bytes = std::mem::size_of_val(self.surface_instance_scratch.as_slice());

        // SAFETY: BufferData replaces the complete store and copies the packed slice
        // synchronously. GL preserves storage needed by queued draws.
        unsafe {
            self.gl.bind_buffer(super::ARRAY_BUFFER, stream.vbo);
            self.gl.buffer_data(
                super::ARRAY_BUFFER,
                bytes as isize,
                self.surface_instance_scratch.as_ptr().cast(),
                super::STATIC_DRAW,
            );
            self.gl.bind_buffer(super::ARRAY_BUFFER, 0);
        }

        // Outside exhaustive mode this frame's end checks the replacement.
        self.check_draw()?;
        self.error_checks.note_retained_upload();
        stream.count = count;
        Ok(())
    }

    pub(super) fn delete_surface_instances(&mut self, stream: super::GlesSurfaceInstances) {
        self.submission.invalidate();

        // SAFETY: Consumes exclusive context handles; zero and invalid handles are tolerated.
        unsafe {
            if stream.vao != 0 {
                self.gl.delete_vertex_arrays(1, &stream.vao);
            }
            if stream.vbo != 0 {
                self.gl.delete_buffers(1, &stream.vbo);
            }
        }
    }

    pub(super) fn draw_surface_instances(
        &mut self,
        program: &GlesRenderProgram,
        path: &GlesSurfacePath,
        stream: &super::GlesSurfaceInstances,
        mvp: &[f32; 16],
        clip: &[f32; 4],
        fill_rule: u32,
    ) -> Result<(), RenderError> {
        if stream.count == 0 {
            return Ok(());
        }

        self.alpha_blend(true)?;
        self.use_surface_program(program);
        let location = |name| self.surface_location(program, name);
        self.program_mat4(program, program.mvp, mvp);
        self.program_vec4(program, location(c"u_clip"), clip);
        self.program_int(program, location(c"u_curves"), 0);
        self.program_float(program, location(c"u_curve_scale"), path.curve_scale);
        self.program_int(program, location(c"u_curve_width"), path.texture_width);
        self.program_int(program, location(c"u_bands"), 1);
        self.program_int(program, location(c"u_band_width"), path.band_width);
        self.program_int(program, location(c"u_fill_rule"), fill_rule as i32);
        let viewport = [self.surface_viewport[0], self.surface_viewport[1], 0.0, 0.0];
        self.program_vec4(program, location(c"u_viewport"), &viewport);
        self.bind_vertex_array(stream.vao);
        // SAFETY: The stream's vertex array points at its own live instance buffer
        // and the path's textures are live in this current context.
        unsafe {
            self.bind_path_textures(path);
            self.gl.draw_arrays_instances(0x0005, 0, 4, stream.count);
            self.release_band_texture();
        }
        self.check_draw()
    }

    pub(super) fn create_gui_batch(
        &mut self,
        kind: super::GuiRecordKind,
        capacity: usize,
    ) -> Result<super::GlesGuiBatch, RenderError> {
        self.submission.invalidate();
        let (stride, _) = gui_record_layout(kind);
        let bytes = capacity
            .checked_mul(stride as usize)
            .and_then(|bytes| isize::try_from(bytes).ok())
            .filter(|_| i32::try_from(capacity).is_ok())
            .ok_or_else(|| RenderError::RenderDevice("too many gui batch records".into()))?;
        // GLES leaves new buffer contents undefined; storage relies on zero records.
        let zeros = vec![0u8; bytes as usize];
        let mut vao = 0;
        let mut vbo = 0;
        // SAFETY: GL allocates exclusive handles for the current context. BufferData
        // copies the live `zeros` slice synchronously, and the attribute offsets index
        // that newly bound buffer rather than client memory.
        unsafe {
            self.gl.gen_vertex_arrays(1, &mut vao);
            self.gl.gen_buffers(1, &mut vbo);
            if vao == 0 || vbo == 0 {
                if vao != 0 {
                    self.gl.delete_vertex_arrays(1, &vao);
                }
                if vbo != 0 {
                    self.gl.delete_buffers(1, &vbo);
                }
                return Err(RenderError::RenderDevice(
                    "gui batch allocation failed".into(),
                ));
            }
            self.bind_vertex_array(vao);
            self.gl.bind_buffer(ARRAY_BUFFER, vbo);
            self.gl
                .buffer_data(ARRAY_BUFFER, bytes, zeros.as_ptr().cast(), DYNAMIC_DRAW);
            self.point_retained_attributes(kind, 0);
            self.bind_vertex_array(0);
            self.gl.bind_buffer(ARRAY_BUFFER, 0);
        }
        let batch = super::GlesGuiBatch {
            vao,
            vbo,
            kind,
            capacity,
            based: std::cell::Cell::new(0),
        };
        if let Err(error) = self.check() {
            self.delete_gui_batch(batch);
            return Err(error);
        }
        Ok(batch)
    }

    pub(super) fn write_gui_batch<R: super::GuiRecord>(
        &mut self,
        batch: &mut super::GlesGuiBatch,
        first: usize,
        records: &[R],
    ) -> Result<(), RenderError> {
        if R::KIND != batch.kind {
            return Err(RenderError::RenderDevice(
                "gui batch write of another record kind".into(),
            ));
        }
        if first
            .checked_add(records.len())
            .is_none_or(|end| end > batch.capacity)
        {
            return Err(RenderError::RenderDevice(
                "gui batch write exceeds its storage".into(),
            ));
        }
        let stride = std::mem::size_of::<R>();
        // SAFETY: The range lies within the allocated store, checked above, and the
        // records are `#[repr(C)]` lanes of the storage's own layout. BufferSubData
        // copies the live `records` slice synchronously; GL keeps the previous contents
        // for queued draws that read them.
        unsafe {
            self.gl.bind_buffer(ARRAY_BUFFER, batch.vbo);
            self.gl.buffer_sub_data(
                ARRAY_BUFFER,
                (first * stride) as isize,
                std::mem::size_of_val(records) as isize,
                records.as_ptr().cast(),
            );
            self.gl.bind_buffer(ARRAY_BUFFER, 0);
        }

        // Outside exhaustive mode this frame's end checks the write.
        self.check_draw()?;
        self.error_checks.note_retained_upload();
        Ok(())
    }

    pub(super) fn delete_gui_batch(&mut self, batch: super::GlesGuiBatch) {
        self.submission.invalidate();
        // SAFETY: Handle deletion is context-checked; invalid handles are tolerated.
        unsafe {
            if batch.vao != 0 {
                self.gl.delete_vertex_arrays(1, &batch.vao);
            }
            if batch.vbo != 0 {
                self.gl.delete_buffers(1, &batch.vbo);
            }
        }
    }

    pub(super) fn set_gui_paint_blocks(
        &mut self,
        program: &GlesRenderProgram,
        blocks: &[[f32; 4]],
    ) -> Result<(), RenderError> {
        if blocks.len() > crate::CANVAS_PAINT_VECTORS {
            return Err(RenderError::RenderDevice(
                "canvas paint blocks exceed their array".into(),
            ));
        }
        if blocks.is_empty() {
            return Ok(());
        }

        self.use_surface_program(program);
        let location = self.surface_location(program, c"u_paint_blocks");
        if location >= 0 {
            // SAFETY: The program is current in this context and owns the location;
            // GL copies the borrowed vectors synchronously and keeps no pointer.
            unsafe {
                self.gl
                    .uniform_vec4(location, blocks.len() as i32, blocks.as_ptr().cast());
            }
        }
        self.check_draw()
    }

    pub(super) fn draw_gui_batch(
        &mut self,
        program: &GlesRenderProgram,
        batch: &super::GlesGuiBatch,
        atlas_texture: Option<&u32>,
        mvp: &[f32; 16],
        first: usize,
        count: usize,
    ) -> Result<(), RenderError> {
        if first
            .checked_add(count)
            .is_none_or(|end| end > batch.capacity)
        {
            return Err(RenderError::RenderDevice(
                "gui batch draw exceeds its storage".into(),
            ));
        }
        self.alpha_blend(true)?;
        self.use_surface_program(program);
        let viewport = [self.surface_viewport[0], self.surface_viewport[1], 0.0, 0.0];
        self.program_mat4(program, program.mvp, mvp);
        self.program_vec4(
            program,
            self.surface_location(program, c"u_viewport"),
            &viewport,
        );
        if atlas_texture.is_some() {
            self.program_int(program, self.surface_location(program, c"u_atlas"), 0);
        }
        self.bind_vertex_array(batch.vao);
        // SAFETY: The bound VAO encapsulates this storage's attribute pointers; a draw
        // from another first record repoints them at that record of the storage's own
        // live buffer, and the drawn range lies within it, checked above. A glyph range
        // binds its live atlas texture. Shape ranges never sample unit 0 but still bind
        // the default texture there, so no leftover integer curve texture stays bound
        // beside the draw.
        unsafe {
            if batch.based.get() != first {
                self.gl.bind_buffer(ARRAY_BUFFER, batch.vbo);
                self.point_retained_attributes(batch.kind, first);
                self.gl.bind_buffer(ARRAY_BUFFER, 0);
                batch.based.set(first);
            }
            self.gl.active_texture(0x84C0);
            self.gl
                .bind_texture(0x0DE1, atlas_texture.copied().unwrap_or(0));
            self.gl
                .draw_arrays_instances(TRIANGLES, 0, GUI_RECORD_VERTICES as i32, count as i32);
        }
        self.check_draw()
    }

    pub(super) fn draw_surface_bitmap(
        &mut self,
        program: &GlesRenderProgram,
        texture: &u32,
        mvp: &[f32; 16],
        placement: &[f32; 4],
        clip: &[f32; 4],
        color: &[f32; 4],
    ) -> Result<(), RenderError> {
        self.alpha_blend(true)?;
        if self.surface_quad_vao == 0 {
            // SAFETY: GL writes one new name owned by this current context.
            unsafe { self.gl.gen_vertex_arrays(1, &mut self.surface_quad_vao) };
            if self.surface_quad_vao == 0 {
                return Err(RenderError::RenderDevice(
                    "surface quad allocation failed".into(),
                ));
            }
        }
        self.use_surface_program(program);
        let location = |name| self.surface_location(program, name);
        self.program_mat4(program, program.mvp, mvp);
        self.program_vec4(program, location(c"u_placement"), placement);
        self.program_vec4(program, location(c"u_clip"), clip);
        self.program_vec4(program, location(c"u_color"), color);
        self.program_int(program, location(c"u_texture"), 0);
        self.bind_vertex_array(self.surface_quad_vao);
        // SAFETY: The texture and attribute-less VAO are live names of this
        // current context; unit 0 keeps the texture until another draw binds one.
        unsafe {
            self.gl.active_texture(0x84C0);
            self.gl.bind_texture(0x0DE1, *texture);
            self.gl.draw_arrays(0x0005, 0, 4);
        }
        self.check_draw()
    }

    pub(super) fn create_glyph_atlas_page(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<super::GlesGlyphAtlasPage, RenderError> {
        self.submission.invalidate();
        let mut texture = 0;
        let mut framebuffer = 0;

        let previous = self.current_target();

        // SAFETY: Context owns new texture and framebuffer handles. Texture is initialized
        // to single-channel R8 coverage with linear filtering and edge clamping, and
        // cleared to zero coverage. The previous draw/read framebuffers and viewport are
        // tracked state, rebound unchanged before returning.
        let complete = unsafe {
            self.gl.gen_textures(1, &mut texture);
            self.gl.gen_framebuffers(1, &mut framebuffer);
            self.gl.bind_texture(0x0DE1, texture);
            self.gl.tex_parameter(0x0DE1, 0x2801, 0x2601); // MIN_FILTER LINEAR
            self.gl.tex_parameter(0x0DE1, 0x2800, 0x2601); // MAG_FILTER LINEAR
            self.gl.tex_parameter(0x0DE1, 0x2802, 0x812F); // WRAP_S CLAMP_TO_EDGE
            self.gl.tex_parameter(0x0DE1, 0x2803, 0x812F); // WRAP_T CLAMP_TO_EDGE
            self.gl.tex_image(
                0x0DE1,
                0,
                0x8229, // R8
                width as i32,
                height as i32,
                0,
                0x1903, // RED
                0x1401, // UNSIGNED_BYTE
                ptr::null(),
            );
            self.gl.bind_texture(0x0DE1, 0);

            // A failed allocation must not bind and clear the borrowed host target.
            let complete = texture != 0 && framebuffer != 0 && {
                self.bind_framebuffers(framebuffer, framebuffer);
                self.gl
                    .framebuffer_texture(0x8D40, 0x8CE0, 0x0DE1, texture, 0);
                self.gl.check_framebuffer(0x8D40) == 0x8CD5
            };
            if complete {
                // Initializing a new atlas page must clear even the texels
                // outside the damaged root rectangle.
                self.gl.disable(0x0C11);
                self.set_viewport([0, 0, width as i32, height as i32]);
                self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
                self.gl.clear(0x00004000); // COLOR_BUFFER_BIT
            }
            self.bind_framebuffers(previous.draw, previous.read);
            self.set_viewport(previous.viewport);
            complete
        };
        self.restore_surface_scissor();

        let checked = self.check();
        if !complete || checked.is_err() {
            // SAFETY: Releases partially allocated texture and framebuffer on failure.
            unsafe {
                if texture != 0 {
                    self.gl.delete_textures(1, &texture);
                }
                if framebuffer != 0 {
                    self.gl.delete_framebuffers(1, &framebuffer);
                }
            }

            // Preserve context loss so the service reaches recovery.
            return Err(checked.err().unwrap_or_else(|| {
                RenderError::RenderDevice("glyph atlas allocation failed".into())
            }));
        }

        Ok(super::GlesGlyphAtlasPage {
            texture,
            framebuffer,
            width,
            height,
        })
    }

    pub(super) fn delete_glyph_atlas_page(&mut self, page: super::GlesGlyphAtlasPage) {
        self.submission.invalidate();
        self.forget_framebuffer(page.framebuffer);

        // SAFETY: Context owns these handles and tolerates invalid handles.
        unsafe {
            if page.framebuffer != 0 {
                self.gl.delete_framebuffers(1, &page.framebuffer);
            }
            if page.texture != 0 {
                self.gl.delete_textures(1, &page.texture);
            }
        }
    }

    pub(super) fn begin_glyph_atlas_page(
        &mut self,
        page: &super::GlesGlyphAtlasPage,
    ) -> Result<(), RenderError> {
        self.submission.invalidate();

        // Switching between pages keeps the target saved by the first begin: the host
        // target, since population runs before any cache repaint and never inside one.
        if self.glyph_atlas_target.is_none() {
            self.glyph_atlas_target = Some((self.current_target(), self.surface_viewport));
        }
        self.surface_viewport = [page.width as f32, page.height as f32];

        // Directs subsequent draw commands to the atlas page framebuffer and viewport.
        // SAFETY: Atlas population must not inherit an image damage scissor.
        unsafe { self.gl.disable(0x0C11) };
        self.bind_framebuffers(page.framebuffer, page.framebuffer);
        self.set_viewport([0, 0, page.width as i32, page.height as i32]);

        Ok(())
    }

    pub(super) fn end_glyph_atlas_page(&mut self) -> Result<(), RenderError> {
        self.restore_provoking_vertex();
        self.submission.invalidate();

        if let Some((target, surface_viewport)) = self.glyph_atlas_target.take() {
            self.surface_viewport = surface_viewport;

            // Restores the saved framebuffer bindings and viewport.
            self.bind_framebuffers(target.draw, target.read);
            self.set_viewport(target.viewport);
        }

        self.restore_surface_scissor();
        self.check()
    }
}
