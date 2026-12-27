use super::super::RenderDevice;
use super::super::retained_records::{gui_record_layout, gui_record_table};
use super::imports::*;
use crate::RenderError;

/// WebGL 2 device backed by this crate's narrow `ipp_gl` browser imports.
///
/// Instantiate with `createWebGlDevice(canvas).imports` under `ipp_gl`, then set
/// its WASM memory before calling Rust. Imports must copy synchronously, retain
/// no component ranges and never reenter Rust. Whole-memory JS views are checked
/// against the current memory buffer after growth, with bounds checked per import.
/// One bridge owns one canvas context.
#[derive(Default)]
pub struct WebGlRenderDevice {
    pub(super) readbacks: Vec<std::rc::Weak<std::cell::Cell<Option<u32>>>>,
    pub(super) completion_fences: std::collections::BTreeSet<u32>,
    uniform_epoch: u64,
    #[cfg(feature = "instrumentation")]
    gpu_queries: super::super::gpu_queries::GpuQueryPool<super::gpu_queries::WebGlGpuQueries>,
    error_checks: super::super::error_checks::RenderDeviceErrorChecks,
    surface_instance_scratch: Vec<[f32; 16]>,
}

/// Context-owned program and retained uniform upload state.
pub struct WebGlRenderProgram {
    id: u32,
    uniforms: std::cell::RefCell<super::super::uniform_cache::RenderUniformCache>,
}

impl WebGlRenderDevice {
    /// Select the context supplied by this WASM instance's host imports.
    pub fn new() -> Self {
        Self::default()
    }

    fn attach_skin(&mut self, id: u32, _asset: &ipp_core::MeshAsset) -> Result<u32, RenderError> {
        if let (Some(indices), Some(weights)) = (_asset.joint_indices(), _asset.joint_weights()) {
            // SAFETY: Validated equal-length arrays are copied synchronously;
            // the bridge retains GPU buffers only and cannot reenter Rust.
            let result = self
                .check(unsafe { mesh_skin(id, indices.as_ptr(), weights.as_ptr(), indices.len()) });
            if let Err(error) = result {
                self.delete_mesh(id);
                return Err(error);
            }
        }
        Ok(id)
    }

    fn error(&self) -> RenderError {
        // SAFETY: No pointers are passed; the import only queries its context.
        if unsafe { is_context_lost() } != 0 {
            return RenderError::ContextLost;
        }

        let mut bytes = [0u8; 2048];
        // SAFETY: The host writes at most capacity bytes synchronously to this
        // exclusively borrowed live array, retaining no pointer or view.
        let count = unsafe { error_message(bytes.as_mut_ptr(), bytes.len()) }.min(bytes.len());
        RenderError::RenderDevice(String::from_utf8_lossy(&bytes[..count]).into_owned())
    }

    pub(super) fn check(&self, status: u32) -> Result<(), RenderError> {
        if status == 0 {
            Err(self.error())
        } else {
            Ok(())
        }
    }
}

impl WebGlRenderDevice {
    /// Pack `instances` into the reused scratch stream after checking that every
    /// descriptor survives the bridge's float encoding.
    fn pack_surface_instances(
        &mut self,
        instances: &[super::super::SurfacePathInstance],
    ) -> Result<(), RenderError> {
        if !super::super::surface_instances::surface_instances_exact(instances) {
            return Err(RenderError::RenderDevice(
                "surface instance atlas exceeds exact descriptor limits".into(),
            ));
        }

        super::super::surface_instances::pack_surface_instances(
            instances,
            &mut self.surface_instance_scratch,
        );
        Ok(())
    }
}

/// Context-local atlas target and its distinct sampleable texture handle.
pub struct WebGlGlyphAtlasPage {
    target: u32,
    texture: u32,
}

// The bridge's `draw_gui_batch` draws this many vertices per record.
const _: () = assert!(crate::services::render::retained::records::GUI_RECORD_VERTICES == 6);

/// Bytes of `records` retained GUI records of `kind`, within the bridge's 32-bit
/// offsets.
fn gui_bytes(kind: super::super::GuiRecordKind, records: usize) -> Result<u32, RenderError> {
    records
        .checked_mul(gui_record_layout(kind).0 as usize)
        .and_then(|bytes| u32::try_from(bytes).ok())
        .ok_or_else(|| {
            RenderError::RenderDevice("retained GUI storage exceeds bridge limits".into())
        })
}

impl RenderDevice for WebGlRenderDevice {
    #[cfg(feature = "instrumentation")]
    fn gl_calls_start(&mut self) -> bool {
        // SAFETY: Scalar import uses this device's live context; retains no Rust pointer.
        unsafe { gl_calls_start() != 0 }
    }

    #[cfg(feature = "instrumentation")]
    fn gl_calls_snapshot(&self) -> Option<super::super::RenderGlCallCounts> {
        // SAFETY: Scalar imports read this context's retained counters without aliases or pointers.
        Some(unsafe {
            super::super::RenderGlCallCounts {
                draws: gl_calls_count(0),
                state: gl_calls_count(1),
                uploads: gl_calls_count(2),
                other: gl_calls_count(3),
                profiler: gl_calls_count(4),
                overflowed: gl_calls_count(5) != 0,
            }
        })
    }

    #[cfg(feature = "instrumentation")]
    fn gl_calls_loss_end(&self) -> Option<u64> {
        // SAFETY: Pure scalar readback from this device's bridge; no memory aliasing.
        unsafe { (gl_calls_count(7) != 0).then(|| gl_calls_count(6)) }
    }

    #[cfg(feature = "instrumentation")]
    fn gl_calls_stop(&mut self) {
        // SAFETY: Scalar import changes only this device's diagnostic capture state.
        unsafe { gl_calls_stop() }
    }

    #[cfg(feature = "instrumentation")]
    fn gpu_capability(&self) -> super::super::RenderGpuCapability {
        self.gpu_queries.capability()
    }

    #[cfg(feature = "instrumentation")]
    fn gpu_start(
        &mut self,
    ) -> Result<super::super::RenderGpuQueryToken, super::super::RenderGpuAvailability> {
        self.gpu_queries.start()
    }

    #[cfg(feature = "instrumentation")]
    fn gpu_end(&mut self, token: super::super::RenderGpuQueryToken) {
        self.gpu_queries.end(token);
    }

    #[cfg(feature = "instrumentation")]
    fn gpu_poll(
        &mut self,
        token: super::super::RenderGpuQueryToken,
    ) -> super::super::RenderGpuAvailability {
        self.gpu_queries.poll(token)
    }

    #[cfg(feature = "instrumentation")]
    fn gpu_stop(&mut self, reason: super::super::RenderGpuAvailability) {
        self.gpu_queries.stop(reason);
    }

    fn set_exhaustive_draw_checks(&mut self, enabled: bool) {
        self.error_checks.set_exhaustive(enabled);
        // SAFETY: The bridge copies a scalar diagnostic setting, retaining no pointers.
        unsafe {
            set_draw_checks(u32::from(enabled));
        }
    }

    fn viewport_limits(&self) -> Option<crate::ViewportLimits> {
        // SAFETY: Scalar capability queries; no Rust memory crosses the boundary and
        // the bridge cannot reenter Rust. A lost or disposed context reports zero.
        let (max_width, max_height) = unsafe { (viewport_limit(0), viewport_limit(1)) };
        (max_width > 0 && max_height > 0).then_some(crate::ViewportLimits {
            max_width,
            max_height,
        })
    }

    type Program = WebGlRenderProgram;

    type Mesh = u32;

    type Texture = u32;
    type TextureReadback = super::texture_readback::WebGlTextureReadback;

    fn create_completion_fence(&mut self) -> Result<u64, RenderError> {
        self.create_fence()
    }

    fn finish_submitted_work(&mut self) -> Result<(), RenderError> {
        self.finish_work()
    }

    fn poll_completion_fence(&mut self, fence: u64) -> Result<bool, RenderError> {
        self.poll_fence(fence)
    }

    fn delete_completion_fence(&mut self, fence: u64) {
        self.delete_fence(fence);
    }

    fn texture_readback_supported(&self) -> bool {
        true
    }

    fn begin_texture_readback(
        &mut self,
        texture: &u32,
        width: u32,
        height: u32,
    ) -> Result<Self::TextureReadback, RenderError> {
        self.stage_texture(*texture, width, height)
    }

    fn poll_texture_readback(
        &mut self,
        readback: &Self::TextureReadback,
    ) -> Result<bool, RenderError> {
        self.poll_texture_stage(readback)
    }

    fn copy_texture_readback(
        &mut self,
        readback: &Self::TextureReadback,
        offset: usize,
        destination: &mut [u8],
    ) -> Result<(), RenderError> {
        self.copy_texture_stage(readback, offset, destination)
    }

    fn delete_texture_readback(&mut self, readback: Self::TextureReadback) {
        self.release_texture_stage(&readback);
    }

    type SurfacePath = u32;

    type SurfaceCacheTarget = u32;

    type SurfaceInstances = u32;

    type ShadowMap = u32;

    type GuiBatch = u32;

    type GlyphAtlasPage = WebGlGlyphAtlasPage;

    fn set_lighting(
        &mut self,
        program: &WebGlRenderProgram,
        model: &[f32; 16],
        normal: &[f32; 16],
        surface: &[f32; 3],
        frame: &crate::RenderLightingFrame,
    ) -> Result<(), RenderError> {
        let changed = program
            .uniforms
            .borrow_mut()
            .lighting(self.uniform_epoch, surface, frame);
        // SAFETY: The bridge copies the live immutable arrays (16, 16, 3, 4, 3 and 128
        // floats) synchronously, retaining no views and never reentering Rust.
        self.check(unsafe {
            set_lighting(
                program.id,
                model.as_ptr(),
                normal.as_ptr(),
                surface.as_ptr(),
                frame.camera.as_ptr(),
                frame.ambient.as_ptr(),
                frame.lights.as_ptr(),
                frame.count,
                changed,
            )
        })
    }

    fn set_surface_intersection(
        &mut self,
        program: &WebGlRenderProgram,
        projection: &[f32; 16],
        inverse: &[f32; 16],
        parameters: &[f32; 4],
    ) -> Result<(), RenderError> {
        // SAFETY: The bridge synchronously copies these live immutable arrays
        // (16, 16 and 4 floats), retaining no views and never reentering Rust.
        self.check(unsafe {
            set_surface_intersection(
                program.id,
                projection.as_ptr(),
                inverse.as_ptr(),
                parameters.as_ptr(),
            )
        })
    }

    fn shadow_map_limit(&self) -> u32 {
        // SAFETY: The context bridge returns scalar cached device limits and retains no references.
        unsafe { shadow_map_limit() }
    }

    fn create_shadow_map(&mut self, size: u32) -> Result<u32, RenderError> {
        // SAFETY: Only a scalar size is passed; the bridge owns allocation/validation.
        let id = unsafe { create_shadow_map(size) };
        self.check(id)?;
        Ok(id)
    }

    fn begin_shadow(&mut self, map: &u32, slot: u32, grid: u32) -> Result<(), RenderError> {
        // SAFETY: The bridge validates its context-scoped handle, no CPU pointer passed.
        self.check(unsafe { begin_shadow(*map, slot, grid) })
    }

    fn end_shadow(&mut self) -> Result<(), RenderError> {
        // SAFETY: The bridge restores its saved target, no CPU data accessed.
        self.check(unsafe { end_shadow() })
    }

    fn bind_shadow(
        &mut self,
        program: &WebGlRenderProgram,
        map: &u32,
        frame: &crate::RenderLightingFrame,
    ) -> Result<(), RenderError> {
        let changed = program
            .uniforms
            .borrow_mut()
            .shadows(self.uniform_epoch, frame);
        // SAFETY: Handles are bridge validated. The live immutable matrix/settings arrays
        // is copied synchronously; no view/pointer survives WASM memory growth.
        self.check(unsafe {
            bind_shadow(
                program.id,
                *map,
                frame.shadow_matrices.as_ptr(),
                frame.shadow_settings.as_ptr(),
                frame.count,
                changed,
            )
        })
    }

    fn delete_shadow_map(&mut self, map: u32) {
        // SAFETY: Consumes this context's handle once; stale handles are harmless.
        unsafe { delete_shadow_map(map) };
    }

    fn prepare_custom_parameters(
        &mut self,
        program: &WebGlRenderProgram,
        words: usize,
        textures: usize,
    ) -> Result<(), RenderError> {
        // SAFETY: The bridge receives scalar limits and a live program handle;
        // allocation happens in its own context with no borrowed CPU data.
        self.check(unsafe { prepare_custom_parameters(program.id, words, textures) })
    }

    fn set_custom_parameters<'a>(
        &mut self,
        program: &WebGlRenderProgram,
        words: &[u32],
        textures: impl ExactSizeIterator<Item = Result<(&'a str, &'a u32), RenderError>>,
        alpha_mode: u32,
        alpha_cutoff: f32,
        portable_sampling: bool,
    ) -> Result<(), RenderError> {
        // SAFETY: Imports copy borrowed words and names synchronously. Resource
        // handles remain owned by this live context throughout each call.
        self.check(unsafe {
            set_custom_parameters(
                program.id,
                words.as_ptr(),
                words.len(),
                textures.len(),
                alpha_mode,
                alpha_cutoff,
            )
        })?;
        for (index, texture) in textures.enumerate() {
            let (name, texture) = texture?;
            // SAFETY: The live name is borrowed only during this synchronous call.
            self.check(unsafe {
                bind_custom_texture(
                    program.id,
                    index,
                    name.as_ptr(),
                    name.len(),
                    *texture,
                    u32::from(portable_sampling),
                )
            })?;
        }
        Ok(())
    }

    fn set_mesh_opacity(
        &mut self,
        program: &WebGlRenderProgram,
        opacity: f32,
    ) -> Result<(), RenderError> {
        // SAFETY: Context-scoped program handle and scalar cross synchronously;
        // the bridge validates ownership and copies the uniform without pointers.
        self.check(unsafe { set_mesh_opacity(program.id, opacity) })
    }

    fn set_alpha_blend(&mut self, enabled: bool) -> Result<(), RenderError> {
        // SAFETY: The import changes only the current context's scalar state.
        self.check(unsafe { set_alpha_blend(u32::from(enabled)) })
    }

    fn set_surface_double_sided(&mut self, enabled: bool) -> Result<(), RenderError> {
        // SAFETY: The import changes only the current context's scalar rasterization state.
        self.check(unsafe { set_surface_double_sided(u32::from(enabled)) })
    }

    fn surface_path_texture_limit(&self) -> u32 {
        // SAFETY: The import reads cached scalar device state, borrows no Rust
        // memory and cannot retain pointers or reenter Rust.
        unsafe { surface_path_texture_limit() }
    }

    fn create_surface_path(
        &mut self,
        texels: &crate::SurfacePathTexels,
    ) -> Result<u32, RenderError> {
        use crate::{SurfaceBandTexels, SurfaceCurveTexels};

        let (curves, curve_bits): (*const u8, u32) = match &texels.curves {
            SurfaceCurveTexels::Int16(values) => (values.as_ptr().cast(), 16),
            SurfaceCurveTexels::Int32(values) => (values.as_ptr().cast(), 32),
        };
        let (bands, band_bits): (*const u8, u32) = match &texels.bands {
            SurfaceBandTexels::Uint16(values) => (values.as_ptr().cast(), 16),
            SurfaceBandTexels::Uint32(values) => (values.as_ptr().cast(), 32),
        };

        // SAFETY: The bridge synchronously copies both complete borrowed texel
        // slices, whose lengths and widths are passed with them, and retains no
        // WASM memory views.
        let path = unsafe {
            create_surface_path(
                curves,
                texels.curves.len(),
                curve_bits,
                texels.curve_scale,
                bands,
                texels.bands.len(),
                band_bits,
                0,
            )
        };
        self.check(path)?;
        Ok(path)
    }

    fn update_surface_path(
        &mut self,
        target: &mut Self::SurfacePath,
        texels: &crate::SurfacePathTexels,
    ) -> Result<bool, RenderError> {
        use crate::{SurfaceBandTexels, SurfaceCurveTexels};

        let (curves, curve_bits): (*const u8, u32) = match &texels.curves {
            SurfaceCurveTexels::Int16(values) => (values.as_ptr().cast(), 16),
            SurfaceCurveTexels::Int32(values) => (values.as_ptr().cast(), 32),
        };
        let (bands, band_bits): (*const u8, u32) = match &texels.bands {
            SurfaceBandTexels::Uint16(values) => (values.as_ptr().cast(), 16),
            SurfaceBandTexels::Uint32(values) => (values.as_ptr().cast(), 32),
        };

        // SAFETY: The bridge synchronously copies both complete borrowed texel
        // slices, whose lengths and widths are passed with them, and retains no
        // WASM memory views.
        let path = unsafe {
            create_surface_path(
                curves,
                texels.curves.len(),
                curve_bits,
                texels.curve_scale,
                bands,
                texels.bands.len(),
                band_bits,
                *target,
            )
        };
        self.check(path)?;
        Ok(true)
    }

    fn draw_surface_path(
        &mut self,
        program: &Self::Program,
        path: &u32,
        bounds: &[f32; 4],
        descriptor: super::super::SurfacePathDescriptor,
        mvp: &[f32; 16],
        placement: &[f32; 4],
        clip: &[f32; 4],
        color: &[f32; 4],
        fill_rule: u32,
    ) -> Result<(), RenderError> {
        // SAFETY: The bridge validates the handle and synchronously copies all
        // fixed live arrays without retaining aliases into WASM memory.
        self.check(unsafe {
            draw_surface_path(
                program.id,
                *path,
                bounds.as_ptr(),
                descriptor.curve_range[0],
                descriptor.curve_range[1],
                descriptor.band_offset,
                mvp.as_ptr(),
                placement.as_ptr(),
                clip.as_ptr(),
                color.as_ptr(),
                fill_rule,
            )
        })
    }

    fn delete_surface_path(&mut self, path: u32) {
        // SAFETY: Consumes the context-owned handle once; stale context handles are harmless.
        unsafe { delete_surface_path(path) };
    }

    fn create_surface_instances(
        &mut self,
        path: &u32,
        instances: &[super::super::SurfacePathInstance],
    ) -> Result<u32, RenderError> {
        self.pack_surface_instances(instances)?;
        // SAFETY: The bridge validates the stream against the path handle and copies
        // the complete packed stream synchronously, retaining no aliases into WASM memory.
        let stream = unsafe {
            create_surface_instances(
                *path,
                self.surface_instance_scratch.as_ptr().cast(),
                self.surface_instance_scratch.len(),
            )
        };
        self.check(stream)?;
        Ok(stream)
    }

    fn update_surface_instances(
        &mut self,
        stream: &mut u32,
        path: &u32,
        instances: &[super::super::SurfacePathInstance],
    ) -> Result<(), RenderError> {
        self.pack_surface_instances(instances)?;
        // SAFETY: As for creation; the bridge replaces the stream's complete store.
        self.check(unsafe {
            update_surface_instances(
                *stream,
                *path,
                self.surface_instance_scratch.as_ptr().cast(),
                self.surface_instance_scratch.len(),
            )
        })?;
        self.error_checks.note_retained_upload();
        Ok(())
    }

    fn delete_surface_instances(&mut self, stream: u32) {
        // SAFETY: Consumes the context-owned handle once; stale context handles are harmless.
        unsafe { delete_surface_instances(stream) };
    }

    fn draw_surface_instances(
        &mut self,
        program: &Self::Program,
        path: &u32,
        stream: &u32,
        mvp: &[f32; 16],
        clip: &[f32; 4],
        fill_rule: u32,
    ) -> Result<(), RenderError> {
        // SAFETY: The bridge validates handles and synchronously copies the fixed
        // live uniform arrays without retaining aliases into WASM memory.
        self.check(unsafe {
            draw_surface_instances(
                program.id,
                *path,
                *stream,
                mvp.as_ptr(),
                clip.as_ptr(),
                fill_rule,
            )
        })
    }

    fn draw_surface_bitmap(
        &mut self,
        program: &Self::Program,
        texture: &Self::Texture,
        mvp: &[f32; 16],
        placement: &[f32; 4],
        clip: &[f32; 4],
        color: &[f32; 4],
    ) -> Result<(), RenderError> {
        // SAFETY: Handles are bridge-validated and fixed arrays are copied synchronously.
        self.check(unsafe {
            draw_surface_bitmap(
                program.id,
                *texture,
                mvp.as_ptr(),
                placement.as_ptr(),
                clip.as_ptr(),
                color.as_ptr(),
            )
        })
    }

    fn set_surface_cache_ownership(
        &mut self,
        target: &mut Self::SurfaceCacheTarget,
        enabled: bool,
    ) -> Result<(), RenderError> {
        // SAFETY: Only context-owned scalar handles cross the synchronous boundary.
        self.check(unsafe { set_surface_cache_ownership(*target, u32::from(enabled)) })
    }

    fn set_canvas_clip(&mut self, planes: &[[f32; 4]]) {
        // SAFETY: The bridge copies these contiguous vec4s during this call and retains no pointer.
        unsafe { set_canvas_clip(planes.as_ptr().cast(), planes.len() as u32) };
    }

    fn set_surface_owner(&mut self, owner: u32) -> Result<(), RenderError> {
        if owner > 0x00ff_ffff {
            return Err(RenderError::UnavailableOutput);
        }
        // SAFETY: Scalar state only; the bridge retains no Rust memory.
        unsafe { set_surface_owner(owner) };
        Ok(())
    }

    fn set_surface_cutout(&mut self, owner: u32) -> Result<(), RenderError> {
        // SAFETY: Scalar state only; the bridge retains no Rust memory.
        unsafe { set_surface_cutout(owner) };
        Ok(())
    }

    fn surface_cache_limit(&self) -> u32 {
        // SAFETY: A scalar capability query; no Rust memory crosses the boundary and
        // the bridge cannot reenter Rust. A lost context reports zero.
        unsafe { surface_cache_limit() }
    }

    fn create_surface_cache_target(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Self::SurfaceCacheTarget, RenderError> {
        // SAFETY: Only scalar dimensions cross the boundary; no Rust memory is borrowed.
        // The bridge returns a never-reused handle, or zero on failure.
        let id = unsafe { create_surface_cache_target(width, height) };
        if id == 0 {
            Err(self.error())
        } else {
            Ok(id)
        }
    }

    fn resize_surface_cache_target(
        &mut self,
        target: &mut Self::SurfaceCacheTarget,
        width: u32,
        height: u32,
    ) -> Result<(), RenderError> {
        // SAFETY: Only scalars cross the boundary; the bridge validates the handle.
        self.check(unsafe { resize_surface_cache_target(*target, width, height) })
    }

    fn set_surface_cache_target_active_size(
        &mut self,
        target: &mut Self::SurfaceCacheTarget,
        width: u32,
        height: u32,
    ) -> Result<(), RenderError> {
        // SAFETY: Only scalars cross the synchronous bridge; it validates the
        // owned handle and active dimensions, retaining no Rust memory.
        self.check(unsafe { set_surface_cache_target_active_size(*target, width, height) })
    }

    fn begin_surface_cache_target(
        &mut self,
        target: &Self::SurfaceCacheTarget,
    ) -> Result<(), RenderError> {
        // SAFETY: Only the scalar handle crosses the boundary; the bridge validates it.
        self.check(unsafe { begin_surface_cache_target(*target, std::ptr::null()) })
    }

    fn begin_surface_cache_region(
        &mut self,
        target: &Self::SurfaceCacheTarget,
        region: Option<[u32; 4]>,
    ) -> Result<(), RenderError> {
        // SAFETY: The optional four-lane array lives through this synchronous
        // call. JS copies its values and retains no WASM memory view.
        self.check(unsafe {
            begin_surface_cache_target(
                *target,
                region
                    .as_ref()
                    .map_or(std::ptr::null(), |rect| rect.as_ptr()),
            )
        })
    }

    fn end_surface_cache_target(&mut self) -> Result<(), RenderError> {
        // SAFETY: No arguments or borrowed memory; the bridge restores its saved
        // target and schedules a frame-end error check without retaining pointers.
        self.check(unsafe { end_surface_cache_target() })
    }

    fn begin_camera_target(
        &mut self,
        target: &mut Self::SurfaceCacheTarget,
        clear: &[f32; 4],
    ) -> Result<(), RenderError> {
        self.uniform_epoch = self.uniform_epoch.wrapping_add(1);
        // SAFETY: The bridge validates the owned handle and copies four live
        // floats synchronously; it retains no pointer across memory growth.
        self.check(unsafe { begin_camera_target(*target, clear.as_ptr()) })
    }

    fn draw_surface_cache(
        &mut self,
        program: &Self::Program,
        target: &Self::SurfaceCacheTarget,
        mvp: &[f32; 16],
        size: &[f32; 2],
        clip: &[f32; 4],
        opacity: f32,
    ) -> Result<(), RenderError> {
        // SAFETY: Handles are bridge-validated and the borrowed fixed arrays are
        // copied synchronously into uniforms; the bridge keeps no view and cannot
        // reenter Rust, so neither borrow is aliased or invalidated.
        self.check(unsafe {
            draw_surface_cache(
                program.id,
                *target,
                mvp.as_ptr(),
                size.as_ptr(),
                clip.as_ptr(),
                opacity,
            )
        })
    }

    fn delete_surface_cache_target(&mut self, target: Self::SurfaceCacheTarget) {
        // SAFETY: Only the scalar handle crosses the boundary; the bridge ignores
        // unknown handles, tolerates context loss and cannot reenter Rust.
        unsafe { delete_surface_cache_target(target) };
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_surface_image_mesh(
        &mut self,
        program: &Self::Program,
        target: &Self::SurfaceCacheTarget,
        mesh: &Self::Mesh,
        mvp: &[f32; 16],
        size: &[f32; 2],
        clip: &[f32; 4],
        opacity: f32,
        flip_image: bool,
        indices: &[[u32; 2]],
    ) -> Result<u32, RenderError> {
        // SAFETY: Fixed arrays remain live through this synchronous bridge call;
        // JS copies uniforms and validates generational handles and index bounds,
        // retaining neither memory views nor Rust references across growth/reentry.
        let result = unsafe {
            draw_surface_image_mesh(
                program.id,
                *target,
                *mesh,
                mvp.as_ptr(),
                size.as_ptr(),
                clip.as_ptr(),
                opacity,
                u32::from(flip_image),
                indices.as_ptr().cast::<u32>(),
                indices.len() as u32,
            )
        };
        self.check(result)?;
        Ok(result - 1)
    }

    fn create_gui_batch(
        &mut self,
        kind: super::super::GuiRecordKind,
        capacity: usize,
    ) -> Result<Self::GuiBatch, RenderError> {
        let bytes = gui_bytes(kind, capacity)?;
        let layout = gui_record_table(kind);
        // SAFETY: `layout` points at a `'static` `#[repr(C)]` table of `u32` words
        // describing `kind`'s records. The bridge bounds-checks and reads it before
        // returning, keeps no view of WASM memory and cannot reenter Rust.
        let id = unsafe { create_gui_batch(bytes, layout) };
        if id == 0 {
            Err(self.error())
        } else {
            Ok(id)
        }
    }

    fn write_gui_batch<R: super::super::GuiRecord>(
        &mut self,
        batch: &mut Self::GuiBatch,
        first: usize,
        records: &[R],
    ) -> Result<(), RenderError> {
        let offset = gui_bytes(R::KIND, first)?;
        let bytes = gui_bytes(R::KIND, records.len())?;
        // SAFETY: `records` is a live, 4-byte-aligned slice of exactly `bytes` bytes of
        // `#[repr(C)]` `f32` lanes. The bridge rejects stale handles, writes outside the
        // storage and offsets that are not whole records of the storage's layout, then
        // copies that range into GL before returning. It keeps no view of WASM memory and
        // cannot reenter Rust.
        self.check(unsafe { write_gui_batch(*batch, offset, records.as_ptr().cast(), bytes) })?;
        self.error_checks.note_retained_upload();
        Ok(())
    }

    fn delete_gui_batch(&mut self, batch: Self::GuiBatch) {
        // SAFETY: Only a scalar handle crosses the boundary; no Rust memory is borrowed.
        // The bridge ignores unknown handles and cannot reenter Rust.
        unsafe { delete_gui_batch(batch) };
    }

    fn set_surface_paint(
        &mut self,
        program: &Self::Program,
        lanes: [f32; 4],
    ) -> Result<(), RenderError> {
        // SAFETY: The live four-word array is copied synchronously by the bridge;
        // it validates the program handle, keeps no memory view and cannot reenter Rust.
        self.check(unsafe { set_surface_paint(program.id, lanes.as_ptr()) })
    }

    fn set_gui_paint_blocks(
        &mut self,
        program: &Self::Program,
        blocks: &[[f32; 4]],
    ) -> Result<(), RenderError> {
        if blocks.len() > crate::CANVAS_PAINT_VECTORS {
            return Err(RenderError::RenderDevice(
                "canvas paint blocks exceed their array".into(),
            ));
        }
        // SAFETY: `blocks` is a live borrowed slice of `blocks.len()` vectors that the
        // bridge copies into the uniform array before returning; the program handle
        // is validated, no view of WASM memory is kept and the bridge cannot reenter
        // Rust.
        self.check(unsafe {
            set_gui_paint_blocks(program.id, blocks.as_ptr().cast(), blocks.len() as u32)
        })
    }

    fn draw_gui_batch(
        &mut self,
        program: &Self::Program,
        batch: &Self::GuiBatch,
        atlas: Option<&Self::Texture>,
        mvp: &[f32; 16],
        first: usize,
        count: usize,
    ) -> Result<(), RenderError> {
        let range = u32::try_from(first)
            .ok()
            .zip(u32::try_from(count).ok())
            .ok_or_else(|| RenderError::RenderDevice("GUI draw exceeds bridge limits".into()))?;
        // SAFETY: `mvp` (16 f32) is a live borrowed array that the bridge reads as a
        // uniform before returning; program, storage and atlas texture handles and the
        // drawn range are validated. No view of WASM memory is kept and the bridge
        // cannot reenter Rust.
        self.check(unsafe {
            draw_gui_batch(
                program.id,
                *batch,
                atlas.copied().unwrap_or(0),
                mvp.as_ptr(),
                range.0,
                range.1,
            )
        })
    }

    fn create_glyph_atlas_page(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Self::GlyphAtlasPage, RenderError> {
        // SAFETY: Only scalar dimensions cross the boundary; no Rust memory is borrowed.
        // The bridge returns zero on failure and cannot reenter Rust.
        let id = unsafe { create_glyph_atlas_page(width, height) };
        if id == 0 {
            Err(self.error())
        } else {
            Ok(WebGlGlyphAtlasPage {
                target: id,
                // SAFETY: This just-created page owns the returned context-local
                // texture handle; the scalar lookup borrows no Rust memory.
                texture: unsafe { glyph_atlas_texture(id) },
            })
        }
    }

    fn delete_glyph_atlas_page(&mut self, page: Self::GlyphAtlasPage) {
        // SAFETY: Only the scalar target handle crosses the boundary; the bridge also
        // releases the page's texture handle, ignores unknown handles and cannot
        // reenter Rust. No Rust memory is borrowed.
        unsafe { delete_glyph_atlas_page(page.target) };
    }

    fn begin_glyph_atlas_page(&mut self, page: &Self::GlyphAtlasPage) -> Result<(), RenderError> {
        // SAFETY: Only the scalar target handle crosses the boundary; the bridge rejects
        // stale handles and cannot reenter Rust. No Rust memory is borrowed.
        self.check(unsafe { begin_glyph_atlas_page(page.target) })
    }

    fn end_glyph_atlas_page(&mut self) -> Result<(), RenderError> {
        // SAFETY: The import takes no arguments and borrows no Rust memory; it restores
        // bridge-owned bindings, checks GL errors and cannot reenter Rust.
        self.check(unsafe { end_glyph_atlas_page() })
    }

    fn glyph_atlas_texture(page: &Self::GlyphAtlasPage) -> &Self::Texture {
        &page.texture
    }

    fn set_instances(&mut self, instances: &[[f32; 20]]) -> Result<(), RenderError> {
        // SAFETY: The host synchronously copies this live immutable WASM slice;
        // no pointer or alias is retained after the import returns.
        self.check(unsafe { set_instances(instances.as_ptr().cast(), instances.len()) })
    }

    fn set_additive(&mut self, enabled: bool) -> Result<(), RenderError> {
        // SAFETY: Scalar host import with no borrowed memory.
        self.check(unsafe { set_additive(u32::from(enabled)) })
    }

    fn create_program(
        &mut self,
        vertex: &str,
        fragment: &str,
    ) -> Result<WebGlRenderProgram, RenderError> {
        let fragment = super::super::surface_ownership::fragment(fragment);
        // SAFETY: Both source slices live through this synchronous call; the
        // bridge copies their UTF8 bytes and retains no WASM memory view.
        let id = unsafe {
            create_program(
                vertex.as_ptr(),
                vertex.len(),
                fragment.as_ptr(),
                fragment.len(),
            )
        };
        self.check(id)?;
        Ok(WebGlRenderProgram {
            id,
            uniforms: Default::default(),
        })
    }

    fn create_mesh(&mut self, asset: &ipp_core::MeshAsset) -> Result<u32, RenderError> {
        let normals = asset
            .normals()
            .map_or(std::ptr::null(), |values| values.as_ptr());
        let colors = asset
            .colors()
            .map_or(std::ptr::null(), |values| values.as_ptr());
        if let Some(uvs) = asset.uvs() {
            let weights = asset
                .texture_weights()
                .map_or(std::ptr::null(), |values| values.as_ptr());
            // SAFETY: Validated streams live immutably through the synchronous
            // import; null denotes absence. No JS view survives memory growth.
            let id = unsafe {
                create_mesh_uv(
                    asset.positions().as_ptr(),
                    asset.vertex_count(),
                    colors,
                    asset.indices().as_ptr(),
                    asset.indices().len(),
                    normals,
                    uvs.as_ptr(),
                    weights,
                )
            };
            self.check(id)?;
            return self.attach_skin(id, asset);
        }

        // SAFETY: The bridge copies live position/color/normal/index slices before
        // returning, retains no views, and treats null optional streams as absent.
        let id = unsafe {
            create_mesh(
                asset.positions().as_ptr(),
                asset.vertex_count(),
                colors,
                asset.indices().as_ptr(),
                asset.indices().len(),
                normals,
            )
        };
        self.check(id)?;
        self.attach_skin(id, asset)
    }

    fn reorder_mesh_indices(&mut self, mesh: &u32, indices: &[u16]) -> Result<(), RenderError> {
        // SAFETY: The bridge validates the live context-owned mesh and copies
        // this immutable slice synchronously. No view survives the call or
        // WASM memory growth, and the bridge requires the original index count.
        let result = unsafe { reorder_mesh_indices(*mesh, indices.as_ptr(), indices.len()) };
        self.check(result)
    }

    fn create_texture(
        &mut self,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<u32, RenderError> {
        // SAFETY: The bridge checks dimensions and the slice length, copies
        // synchronously and retains no pointer or WASM memory view.
        let id = unsafe { create_texture(width, height, pixels.as_ptr(), pixels.len()) };
        self.check(id)?;
        Ok(id)
    }

    fn allocate_texture(&mut self, width: u32, height: u32) -> Result<u32, RenderError> {
        // SAFETY: Null/zero requests allocation only; the bridge reads no CPU data.
        let id = unsafe { create_texture(width, height, std::ptr::null(), 0) };
        self.check(id)?;
        Ok(id)
    }

    fn upload_texture_rows(
        &mut self,
        texture: &u32,
        width: u32,
        first_row: u32,
        rows: u32,
        pixels: &[u8],
    ) -> Result<(), RenderError> {
        // SAFETY: The bridge validates dimensions, handle and slice extent before
        // synchronously copying. It retains no pointer/view and cannot reenter Rust.
        let status = unsafe {
            upload_texture_rows(
                *texture,
                width,
                first_row,
                rows,
                pixels.as_ptr(),
                pixels.len(),
            )
        };
        self.check(status)
    }

    fn begin_camera_effects(
        &mut self,
        projection: &ipp_core::components::Camera,
        view_projection: &[f32; 16],
        clear: &[f32; 4],
    ) -> Result<bool, RenderError> {
        let inverse = crate::services::render::surface::analytic::inverse(*view_projection)?;

        // SAFETY: The import copies two live matrices and the clear color
        // synchronously, without retaining views or reentering Rust.
        let status = unsafe {
            begin_camera_effects(
                projection.bloom,
                projection.reflections,
                view_projection.as_ptr(),
                inverse.as_ptr(),
                clear.as_ptr(),
            )
        };
        self.check(status)?;

        Ok(status == 1)
    }

    fn begin_planar_reflections(&mut self) -> Result<(), RenderError> {
        // SAFETY: The import changes only device-owned GL state.
        self.check(unsafe { begin_planar_reflections() })
    }

    fn set_reflection_plane(
        &mut self,
        program: &Self::Program,
        height: f32,
    ) -> Result<(), RenderError> {
        // SAFETY: Only a live program handle and scalar are passed.
        self.check(unsafe { set_reflection_plane(program.id, height) })
    }

    fn resolve_reflections(&mut self) -> Result<(), RenderError> {
        // SAFETY: The import reads only device-owned GL resources.
        self.check(unsafe { resolve_reflections() })
    }

    fn end_camera_effects(&mut self, present: bool) -> Result<(), RenderError> {
        // SAFETY: Only a scalar is passed. The import restores GL state.
        self.check(unsafe { end_camera_effects(u32::from(present)) })
    }

    fn clear_depth(&mut self) -> Result<(), RenderError> {
        // SAFETY: Import changes only GL state; no memory or handles cross it.
        self.check(unsafe { clear_depth() })
    }

    fn begin_frame(
        &mut self,
        width: u32,
        height: u32,
        clear: &[f32; 4],
    ) -> Result<(), RenderError> {
        self.uniform_epoch = self.uniform_epoch.wrapping_add(1);
        // SAFETY: The bridge reads exactly four live f32 values synchronously.
        {
            let vertex = crate::services::render::embedded_shader!("shaders/present.vert");
            let fragment = crate::services::render::embedded_shader!("shaders/present.frag");
            // SAFETY: Imports synchronously copy source/clear bytes; every slice
            // remains live for the call and no views survive memory growth.
            self.check(unsafe {
                begin_frame(
                    width,
                    height,
                    clear.as_ptr(),
                    vertex.as_ptr(),
                    vertex.len(),
                    fragment.as_ptr(),
                    fragment.len(),
                )
            })
        }
    }

    fn set_skin_palette(
        &mut self,
        program: &WebGlRenderProgram,
        palette: &[[f32; 16]],
    ) -> Result<(), RenderError> {
        // SAFETY: Validated matrix slices live through the synchronous import;
        // JS copies uniforms from current, bounds-checked ranges without retaining component pointers.
        self.check(unsafe { set_skin_palette(program.id, palette.as_ptr(), palette.len()) })
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        program: &WebGlRenderProgram,
        mesh: &u32,
        mvp: &[f32; 16],
        material: &[f32; 3],
        pose: Option<(&Self::Mesh, f32)>,
        texture: Option<&u32>,
    ) -> Result<(), RenderError> {
        if let Some((target, weight)) = pose {
            let texture = texture.copied().unwrap_or(0);
            // SAFETY: Uniform arrays are copied synchronously. Live GPU mesh
            // handles are borrowed only for this draw; the bridge releases VAO
            // target-buffer references before returning and never reenters Rust.
            return self.check(unsafe {
                draw_pose(
                    program.id,
                    *mesh,
                    mvp.as_ptr(),
                    material.as_ptr(),
                    texture,
                    *target,
                    weight,
                )
            });
        }
        // SAFETY: Handles are context-scoped and bridge-validated. The uniform
        // arrays are live immutable borrows copied synchronously by WebGL.

        // SAFETY: Same context handles and synchronous immutable uniform reads
        // as the untextured call; zero explicitly means no texture.
        let status = unsafe {
            draw_textured(
                program.id,
                *mesh,
                mvp.as_ptr(),
                material.as_ptr(),
                texture.copied().unwrap_or(0),
            )
        };
        self.check(status)
    }

    fn end_frame(&mut self) -> Result<(), RenderError> {
        let check = u32::from(self.error_checks.frame_end_checks());
        // SAFETY: A scalar flag crosses the boundary. The import presents and,
        // when asked, polls the error state; it always reports a lost context
        // and retains no Rust data.
        self.check(unsafe { end_frame(check) })
    }

    fn delete_mesh(&mut self, mesh: u32) {
        // SAFETY: The bridge removes only this context's handle. Unknown/stale
        // handles after context loss are harmless and IDs are never recycled.
        unsafe { delete_mesh(mesh) };
    }

    fn delete_texture(&mut self, texture: u32) {
        // SAFETY: The bridge consumes only this handle; stale IDs are harmless.
        unsafe { delete_texture(texture) };
    }

    fn delete_program(&mut self, program: WebGlRenderProgram) {
        // SAFETY: As for mesh deletion, stale context handles are harmless.
        unsafe { delete_program(program.id) };
    }
}
