use super::*;

/// Vertex attribute locations used by the widest built-in layout: instanced
/// particles beside the position, normal, texture, weight, pose and skin streams.
const REQUIRED_VERTEX_ATTRIBUTES: i32 = 14;

impl GlesRenderDevice {
    /// Load the required GLES entry points and validate the unlit baseline.
    ///
    /// The host target must provide a depth buffer and accept already encoded
    /// sRGB output without a second conversion (for example an RGBA8 target).
    ///
    /// # Safety
    /// The loader must return the exact GLES function signatures for the names
    /// requested, valid until this device and all renderer resources are dropped.
    /// A GLES 3 context must remain current on this thread for every operation,
    /// including destruction. The host must drop the renderer before destroying
    /// that context and must not concurrently mutate its GL state.
    pub unsafe fn from_loader(
        mut loader: impl FnMut(&CStr) -> *const c_void,
    ) -> Result<Self, RenderError> {
        // SAFETY: The caller guarantees entry point signatures and lifetimes.
        let gl = unsafe { Functions::load(&mut loader)? };
        // SAFETY: The caller provides a current context. GL owns a terminated
        // version string valid while this context remains alive; we only read it.
        let version = unsafe { gl.get_string(0x1F02) };
        if version.is_null() {
            return Err(RenderError::RenderDevice("no current GLES context".into()));
        }

        // SAFETY: The non-null GL version pointer is terminated and live above.
        let version = unsafe { CStr::from_ptr(version.cast()) }.to_string_lossy();
        if !version.starts_with("OpenGL ES 3.") {
            return Err(RenderError::RenderDevice(format!(
                "GLES 3 required, got {version}"
            )));
        }

        let mut attributes = 0;
        let mut depth = 0;
        let mut max_viewport = [0; 2];
        // SAFETY: Each query writes its specified scalar/two-element result into
        // live exclusively borrowed storage. The GL context remains current.
        unsafe {
            gl.get_integer(0x8869, &mut attributes);
            gl.get_integer(0x0D56, &mut depth);
            gl.get_integer(0x0D3A, max_viewport.as_mut_ptr());
        }
        if attributes < REQUIRED_VERTEX_ATTRIBUTES
            || depth < 16
            || max_viewport.iter().any(|value| *value <= 0)
        {
            return Err(RenderError::RenderDevice(
                "GLES attributes/depth/viewport baseline unavailable".into(),
            ));
        }

        let max_texture_size = {
            let mut limit = 0;
            // SAFETY: Current context writes one integer into exclusive storage.
            unsafe { gl.get_integer(0x0D33, &mut limit) };
            if limit <= 0 {
                return Err(RenderError::RenderDevice(
                    "GLES texture size baseline unavailable".into(),
                ));
            }
            limit as u32
        };

        let max_renderbuffer_size = {
            let mut limit = 0;
            // SAFETY: Current context writes one integer into exclusive storage.
            unsafe { gl.get_integer(0x84E8, &mut limit) };
            if limit <= 0 {
                return Err(RenderError::RenderDevice(
                    "GLES renderbuffer size baseline unavailable".into(),
                ));
            }
            limit as u32
        };

        let mut max_parameter_bytes = 0;
        let mut vertex_units = 0;
        let mut fragment_units = 0;
        // SAFETY: The current context writes its fixed limits into exclusive locals.
        unsafe {
            gl.get_integer(0x8A30, &mut max_parameter_bytes);
            gl.get_integer(0x8B4C, &mut vertex_units);
            gl.get_integer(0x8872, &mut fragment_units);
        }

        let (frame_check_interval, reset_status) =
            // SAFETY: The caller's loader contract covers optional entry points,
            // and the constructor's context is current.
            unsafe { context_loss_reporting(&gl, &version, &mut loader) };

        #[cfg(feature = "instrumentation")]
        // SAFETY: Same current context and exact-signature loader contract as required entry points.
        let gpu_queries = super::super::gpu_queries::GpuQueryPool::new(unsafe {
            gpu_queries::GlesGpuQueries::load(&gl, reset_status, &mut loader)
        });

        // SAFETY: The same current context and loader cover optional ANGLE entry points.
        let provoking_vertex = unsafe { provoking_vertex::ProvokingVertex::load(&gl, &mut loader) };

        let device = Self {
            provoking_vertex,
            readbacks: Vec::new(),
            completion_fences: Default::default(),
            offscreen: Default::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            texture_extents: Default::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            external_image_copy: None,
            gl,
            #[cfg(feature = "instrumentation")]
            gpu_queries,
            parameter_buffer: 0,
            portable_sampler: 0,
            parameter_capacity: 0,
            max_parameter_bytes: max_parameter_bytes.max(0) as usize,
            max_parameter_textures: vertex_units.min(fragment_units).max(0) as usize,
            submission: Default::default(),
            instance_buffer: 0,
            instance_capacity: 0,
            instance_count: 0,
            linear_target: None,
            presentation_target: None,
            root_scissor: None,
            max_viewport,
            max_texture_size,
            max_renderbuffer_size,
            error_checks: super::super::error_checks::RenderDeviceErrorChecks::sampled(
                frame_check_interval,
            ),
            reset_status,
            targets: Default::default(),
            surface_quad_vao: 0,
            glyph_atlas_target: None,
            surface_instance_scratch: Vec::new(),
            surface_viewport: [1.0, 1.0],
            surface_cache_target: None,
            shadow_target: None,
            _thread: PhantomData,
        };
        device.check()?;
        Ok(device)
    }

    pub(super) fn upload_attribute<T>(
        &self,
        slot: u32,
        width: i32,
        format: u32,
        normalized: bool,
        values: &[T],
    ) -> Result<u32, RenderError> {
        let mut buffer = 0;
        // SAFETY: The caller binds this mesh's VAO; GL copies the live immutable
        // slice synchronously. The enabled attribute stores a GPU offset only.
        // T is used solely to copy its bytes; no CPU alias is constructed.
        unsafe {
            self.gl.gen_buffers(1, &mut buffer);
            if buffer == 0 {
                return Err(RenderError::RenderDevice(
                    "attribute allocation failed".into(),
                ));
            }
            self.gl.bind_buffer(ARRAY_BUFFER, buffer);
            self.gl.buffer_data(
                ARRAY_BUFFER,
                std::mem::size_of_val(values) as isize,
                values.as_ptr().cast(),
                STATIC_DRAW,
            );
            self.gl.enable_attrib(slot);
            self.gl
                .attrib_pointer(slot, width, format, u8::from(normalized), 0, ptr::null());
        }
        Ok(buffer)
    }

    pub(super) fn check_draw(&self) -> Result<(), RenderError> {
        if self.error_checks.exhaustive() {
            self.check()
        } else {
            Ok(())
        }
    }

    /// End-of-frame check on sampled frames; unchecked frames still report
    /// context loss when the context delivers reset notifications.
    pub(super) fn check_frame_end(&mut self) -> Result<(), RenderError> {
        if self.error_checks.frame_end_checks() {
            return self.check();
        }
        match self.reset_status {
            Some(status) => {
                #[cfg(feature = "instrumentation")]
                self.gl
                    .calls
                    .record(super::super::gl_call_counts::GlCallCategory::Other);
                // SAFETY: Loaded for a GLES 3.2 context reporting resets; the query
                // takes no arguments and only reads the context's reset status.
                if unsafe { status() } != 0 {
                    Err(RenderError::ContextLost)
                } else {
                    Ok(())
                }
            }
            None => Ok(()),
        }
    }

    pub(super) fn check(&self) -> Result<(), RenderError> {
        // SAFETY: The constructor's context/lifetime contract still holds; this
        // query passes no pointers and changes only GL error state.
        match unsafe { self.gl.get_error() } {
            0 => Ok(()),
            0x0507 => Err(RenderError::ContextLost),
            error => Err(RenderError::RenderDevice(format!(
                "GLES error 0x{error:04x}"
            ))),
        }
    }

    pub(super) fn shader(&self, kind: u32, source: &str) -> Result<u32, RenderError> {
        let length = i32::try_from(source.len())
            .map_err(|_| RenderError::RenderDevice("shader source too large".into()))?;
        let pointer = source.as_ptr().cast();
        // SAFETY: The context is current. shaderSource copies exactly length
        // live source bytes synchronously. Status writes to exclusive local
        // storage. Failed shader handles are deleted before returning.
        unsafe {
            let shader = self.gl.create_shader(kind);
            if shader == 0 {
                return Err(RenderError::RenderDevice("shader allocation failed".into()));
            }

            self.gl.shader_source(shader, 1, &pointer, &length);
            self.gl.compile_shader(shader);
            let mut status = 0;
            self.gl.shader_iv(shader, COMPILE_STATUS, &mut status);
            if status == 0 {
                let log = self.log(shader, true);
                self.gl.delete_shader(shader);
                return Err(RenderError::RenderDevice(log));
            }

            Ok(shader)
        }
    }

    pub(super) fn log(&self, id: u32, shader: bool) -> String {
        let mut length = 0;
        let mut written = 0;
        // SAFETY: id is a live shader/program from this context. Queries write
        // only their scalar result. Log output is bounded by the allocated
        // buffer capacity and is not retained by GL.
        unsafe {
            if shader {
                self.gl.shader_iv(id, INFO_LOG_LENGTH, &mut length);
            } else {
                self.gl.program_iv(id, INFO_LOG_LENGTH, &mut length);
            }
            let mut bytes = vec![0; length.clamp(1, 65536) as usize];
            if shader {
                self.gl.shader_log(
                    id,
                    bytes.len() as i32,
                    &mut written,
                    bytes.as_mut_ptr().cast(),
                );
            } else {
                self.gl.program_log(
                    id,
                    bytes.len() as i32,
                    &mut written,
                    bytes.as_mut_ptr().cast(),
                );
            }

            let count = (written.max(0) as usize).min(bytes.len());
            String::from_utf8_lossy(&bytes[..count]).into_owned()
        }
    }
}

/// How often frame ends poll the error state, and the reset query that reports
/// loss on unchecked frames.
///
/// GLES 3.2 contexts state whether they report resets. A context without reset
/// notification never reports loss, so frame ends are sampled. One that loses
/// its context on reset is sampled too, with `glGetGraphicsResetStatus` on the
/// other frames. Older contexts, or a strategy that cannot be read, check every
/// frame end so loss is always reported within its frame.
///
/// # Safety
/// The context is current and `loader` meets the [`GlesRenderDevice::from_loader`]
/// contract for the entry points it returns.
unsafe fn context_loss_reporting(
    gl: &Functions,
    version: &str,
    loader: &mut impl FnMut(&CStr) -> *const c_void,
) -> (u32, Option<unsafe extern "system" fn() -> u32>) {
    const RESET_NOTIFICATION_STRATEGY: u32 = 0x8256;
    const NO_RESET_NOTIFICATION: i32 = 0x8261;
    const LOSE_CONTEXT_ON_RESET: i32 = 0x8252;
    const EVERY_FRAME: (u32, Option<unsafe extern "system" fn() -> u32>) = (1, None);

    let minor = version
        .strip_prefix("OpenGL ES 3.")
        .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|digits| digits.parse::<u32>().ok())
        .unwrap_or(0);
    if minor < 2 {
        return EVERY_FRAME;
    }

    let mut strategy = 0;
    // SAFETY: A core GLES 3.2 query writing one integer into this exclusive
    // local; an unexpected error is read back and cleared immediately.
    let error = unsafe {
        gl.get_integer(RESET_NOTIFICATION_STRATEGY, &mut strategy);
        gl.get_error()
    };
    match (error, strategy) {
        (0, NO_RESET_NOTIFICATION) => (super::super::error_checks::FRAME_CHECK_INTERVAL, None),
        (0, LOSE_CONTEXT_ON_RESET) => {
            let address = loader(c"glGetGraphicsResetStatus");
            if address.is_null() {
                return EVERY_FRAME;
            }
            // SAFETY: GLES 3.2 core defines this entry point with no arguments
            // and an enum result; the loader contract keeps it callable while
            // the device lives.
            let status = unsafe {
                std::mem::transmute::<*const c_void, unsafe extern "system" fn() -> u32>(address)
            };
            (
                super::super::error_checks::FRAME_CHECK_INTERVAL,
                Some(status),
            )
        }
        _ => EVERY_FRAME,
    }
}
