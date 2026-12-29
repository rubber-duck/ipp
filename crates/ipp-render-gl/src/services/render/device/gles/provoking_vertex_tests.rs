use super::*;

thread_local! {
    static CONVENTION: Cell<u32> = const { Cell::new(LAST) };
    static CHANGES: Cell<usize> = const { Cell::new(0) };
    static METAL: Cell<bool> = const { Cell::new(true) };
    static SUPPORTED: Cell<bool> = const { Cell::new(true) };
}

unsafe extern "system" fn string(name: u32) -> *const u8 {
    match name {
        0x1F01 if METAL.get() => c"ANGLE (Apple, ANGLE Metal Renderer: Apple M4)",
        0x1F01 => c"ANGLE (Other, OpenGL)",
        0x1F03 if SUPPORTED.get() => c"GL_A GL_ANGLE_provoking_vertex GL_B",
        _ => c"GL_ANGLE_provoking_vertex_other",
    }
    .as_ptr()
    .cast()
}

unsafe extern "system" fn integer(_: u32, result: *mut i32) {
    // SAFETY: The caller supplies one exclusive scalar for the convention.
    unsafe { result.write(CONVENTION.get() as i32) };
}

unsafe extern "system" fn set(mode: u32) {
    CONVENTION.set(mode);
    CHANGES.set(CHANGES.get() + 1);
}

#[test]
fn requires_metal_exact_extension_and_entrypoint_and_preserves_host_state() {
    // SAFETY: Test callbacks have the exact signatures, static lifetimes
    // and write only the specified query outputs. No GL handles are used.
    let gl = unsafe {
        Functions::load(|name| match name.to_bytes() {
            b"glGetString" => string as *const () as *const c_void,
            b"glGetIntegerv" => integer as *const () as *const c_void,
            _ => Functions::test_pointer(name),
        })
    }
    .unwrap();
    // SAFETY: The optional static callback accepts just the specified enum.
    let load = |entry| unsafe {
        ProvokingVertex::load(&gl, &mut |name| {
            assert_eq!(name, c"glProvokingVertexANGLE");
            if entry {
                set as *const () as *const c_void
            } else {
                std::ptr::null()
            }
        })
    };
    METAL.set(false);
    assert!(load(true).is_none());
    METAL.set(true);
    SUPPORTED.set(false);
    assert!(load(true).is_none());
    SUPPORTED.set(true);
    assert!(load(false).is_none());

    let state = load(true).unwrap();
    state.select(&gl, true);
    state.select(&gl, true);
    assert_eq!((CONVENTION.get(), CHANGES.get()), (FIRST, 1));
    state.select(&gl, false);
    state.select(&gl, false);
    assert_eq!((CONVENTION.get(), CHANGES.get()), (LAST, 2));

    CONVENTION.set(FIRST);
    state.select(&gl, true);
    state.select(&gl, false);
    assert_eq!((CONVENTION.get(), CHANGES.get()), (FIRST, 2));
}
