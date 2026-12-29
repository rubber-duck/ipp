//! Context-local bindings, invalidated at Host and resource lifetime boundaries.

use super::*;
use std::cell::Cell;

#[derive(Default)]
pub(super) struct GlesSubmissionState {
    pub surface_double_sided: Cell<Option<bool>>,
    pub clip_planes: Vec<[f32; 4]>,
    pub clip_epoch: u64,
    pub clip_uniforms: std::cell::RefCell<std::collections::BTreeMap<u32, (i32, u64)>>,
    pub surface_owner: Cell<u32>,
    pub surface_cutout: Cell<u32>,
    pub owner_uniforms: std::cell::RefCell<std::collections::BTreeMap<u32, (i32, Option<u32>)>>,
    pub epoch: Cell<u64>,
    pub shadow_texture: Cell<Option<u32>>,
    program: Cell<Option<u32>>,
    vertex_array: Cell<Option<u32>>,
    /// Applied blend mode: 1 opaque, 2 straight alpha, 3 additive and 4
    /// premultiplied Surface cache composition.
    pub blend: Cell<Option<u8>>,
}

impl GlesSubmissionState {
    pub(super) fn invalidate(&self) {
        self.epoch.set(self.epoch.get().wrapping_add(1));
        self.shadow_texture.set(None);
        self.program.set(None);
        self.vertex_array.set(None);
        self.blend.set(None);
        self.surface_double_sided.set(None);
    }
}

impl GlesRenderDevice {
    pub(super) fn use_program(&self, program: u32) {
        self.restore_provoking_vertex();
        self.bind_program(program);
    }

    pub(super) fn bind_program(&self, program: u32) {
        if self.submission.program.replace(Some(program)) != Some(program) {
            // SAFETY: The current context owns the live program. All renderer
            // program changes use this helper; deletion and Host entry invalidate
            // the cache before names can be reused. No CPU pointer is passed.
            unsafe { self.gl.use_program(program) };
        }
        if program == 0 {
            return;
        }

        if self.submission.clip_epoch != 0 {
            let mut uniforms = self.submission.clip_uniforms.borrow_mut();
            let (location, epoch) = uniforms.entry(program).or_insert_with(|| {
                // SAFETY: The context owns the bound program and GL copies the static name.
                (
                    unsafe {
                        self.gl
                            .uniform_location(program, c"u_canvas_planes[0]".as_ptr())
                    },
                    0,
                )
            });
            if *epoch != self.submission.clip_epoch {
                *epoch = self.submission.clip_epoch;
                if *location >= 0 {
                    let values = &self.submission.clip_planes;
                    // SAFETY: The current program owns this uniform and GL synchronously copies the contiguous vec4s.
                    unsafe {
                        self.gl
                            .uniform_vec4(*location, values.len() as i32, values.as_ptr().cast())
                    };
                }
            }
        }

        let owner = self.submission.surface_owner.get();
        let mut uniforms = self.submission.owner_uniforms.borrow_mut();
        let (location, previous) = uniforms.entry(program).or_insert_with(|| {
            // SAFETY: The program is live in this context; GL copies the static name.
            (
                unsafe {
                    self.gl
                        .uniform_location(program, c"u_surface_owner".as_ptr())
                },
                None,
            )
        });
        if previous.replace(owner) != Some(owner) && *location >= 0 {
            // SAFETY: The matching program is current; scalar upload retains no pointer.
            unsafe { self.gl.uniform_float(*location, owner as f32) };
        }
    }

    pub(super) fn bind_vertex_array(&self, vao: u32) {
        if self.submission.vertex_array.replace(Some(vao)) != Some(vao) {
            // SAFETY: The current context owns this VAO. Upload, draw and cleanup
            // use this helper; deletion and Host entry invalidate cached names.
            // Attribute changes still happen on the selected VAO as before.
            unsafe { self.gl.bind_vertex_array(vao) };
        }
    }
}
