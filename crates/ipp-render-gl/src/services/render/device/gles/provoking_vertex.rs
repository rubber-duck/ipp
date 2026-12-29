//! ANGLE Metal otherwise generates replacement indices to emulate GLES's
//! last-vertex convention, even when every vertex supplies the same flat data.

use super::{Functions, GlesRenderDevice};
use std::cell::Cell;
use std::ffi::{CStr, c_void};

const FIRST: u32 = 0x8E4D;
const LAST: u32 = 0x8E4E;
const PROVOKING_VERTEX: u32 = 0x8E4F;
type SetConvention = unsafe extern "system" fn(u32);

pub(super) struct ProvokingVertex {
    set: SetConvention,
    previous: Cell<Option<u32>>,
}

/// Only the reviewed Surface layouts qualify. Paths and bitmaps use uniforms,
/// GUI records and glyphs use divisor-one attributes, and image meshes use a
/// constant. Never infer equivalence from the presence of a flat varying.
pub(super) fn uniform_flat_outputs(vertex: &str) -> bool {
    [
        embedded_shader!("shaders/surface.vert"),
        embedded_shader!("shaders/surface_instanced.vert"),
        embedded_shader!("shaders/surface_bitmap.vert"),
        embedded_shader!("shaders/surface_image.vert"),
        embedded_shader!("shaders/surface_gui.vert"),
        embedded_shader!("shaders/surface_glyph.vert"),
    ]
    .contains(&vertex)
}

impl ProvokingVertex {
    /// # Safety
    /// Requires the current context and loader contract of GlesRenderDevice::from_loader.
    pub(super) unsafe fn load(
        gl: &Functions,
        loader: &mut impl FnMut(&CStr) -> *const c_void,
    ) -> Option<Self> {
        let string = |name| {
            // SAFETY: Both GLES string queries return context-owned, terminated
            // strings when available. They are read only during construction.
            unsafe {
                let ptr = gl.get_string(name);
                (!ptr.is_null()).then(|| CStr::from_ptr(ptr.cast()).to_string_lossy())
            }
        };
        let renderer = string(0x1F01)?;
        if !renderer.starts_with("ANGLE (")
            || !renderer.contains("ANGLE Metal Renderer")
            || !string(0x1F03)?
                .split_ascii_whitespace()
                .any(|name| name == "GL_ANGLE_provoking_vertex")
        {
            return None;
        }
        let address = loader(c"glProvokingVertexANGLE");
        if address.is_null() {
            return None;
        }

        // SAFETY: The advertised extension defines this exact signature and
        // the Host keeps the non-null entry point live for the device lifetime.
        let set = unsafe { std::mem::transmute::<*const c_void, SetConvention>(address) };
        Some(Self {
            set,
            previous: Cell::new(None),
        })
    }

    fn select(&self, gl: &Functions, first: bool) {
        if first {
            if self.previous.get().is_some() {
                return;
            }

            let mut mode = 0;
            // SAFETY: The current context supports the extension. The query
            // writes just one integer into this exclusively borrowed local.
            unsafe { gl.get_integer(PROVOKING_VERTEX, &mut mode) };
            if matches!(mode as u32, FIRST | LAST) {
                self.previous.set(Some(mode as u32));
                if mode as u32 == LAST {
                    // SAFETY: This context owns the entry point. Scalar enum only.
                    unsafe { (self.set)(FIRST) };
                }
            }
        } else if self.previous.take() == Some(LAST) {
            // SAFETY: Restore the same live context before another pipeline
            // or the Host can observe the override. No pointer is passed.
            unsafe { (self.set)(LAST) };
        }
    }
}

impl GlesRenderDevice {
    pub(super) fn restore_provoking_vertex(&self) {
        if let Some(state) = &self.provoking_vertex {
            state.select(&self.gl, false);
        }
    }

    pub(super) fn use_surface_program(&self, program: &super::GlesRenderProgram) {
        if let Some(state) = &self.provoking_vertex {
            state.select(&self.gl, program.uniform_flat_outputs);
        }
        self.bind_program(program.id);
    }
}

#[cfg(test)]
#[path = "provoking_vertex_tests.rs"]
mod tests;
