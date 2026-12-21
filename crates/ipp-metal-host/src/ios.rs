//! Run the Metal Host on the UIKit application's dedicated rendering thread.
use std::{
    cell::RefCell,
    ffi::{CStr, OsStr, c_char},
    net::TcpListener,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use objc2::rc::Retained;
use objc2_quartz_core::CAMetalLayer;

use crate::host_services::{MetalHostServices, set_read_sources};

thread_local! {
    static PRESENTATION: RefCell<Option<(Retained<CAMetalLayer>, PathBuf)>> = const { RefCell::new(None) };
}

pub(super) fn attach_layer(renderer: &ipp_render_metal::MetalRenderService) -> Result<(), String> {
    let (layer, documents) = PRESENTATION
        .take()
        .ok_or("Missing UIKit presentation layer")?;
    let description = format!(
        "{}\n{}\n",
        renderer.device_name(),
        if cfg!(feature = "instrumentation") {
            "instrumented"
        } else {
            "ordinary"
        }
    );

    renderer
        .set_presentation_layer(Some(layer))
        .map_err(|error| error.to_string())?;
    std::fs::write(documents.join("metal.txt"), description).map_err(|error| error.to_string())
}

/// Application-supplied read mount, matching include/ipp_ios.h.
#[repr(C)]
pub struct IosReadSource {
    prefix: *const c_char,
    directory: *const c_char,
}

fn serve(
    sources: Vec<(String, PathBuf)>,
    port: u16,
    documents: &Path,
    layer: Retained<CAMetalLayer>,
) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::write(
        documents.join("contract.bin"),
        ipp_protocol::contract::export_contract(),
    )?;

    set_read_sources(sources)?;
    PRESENTATION.set(Some((layer, documents.to_path_buf())));

    ipp_server::diagnostics::install(ipp_core::diagnostics::Level::Info, 0);
    ipp_server::websocket::serve_with::<MetalHostServices>(
        TcpListener::bind(("127.0.0.1", port))?,
        ipp_server::websocket::ServeOptions {
            uncapped: true,
            ..Default::default()
        },
        |address| {
            eprintln!("IPP iOS Host ready at {address}");
            Ok(())
        },
    )?;
    Ok(())
}

/// Run the application's Metal Host once on its dedicated thread.
///
/// # Safety
/// UIKit lends a live layer, two terminated paths and an immutable array of
/// `count` sources with terminated strings for the duration of this call.
/// A zero count permits a null array pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ipp_ios_run(
    layer: *mut CAMetalLayer,
    assets: *const c_char,
    documents: *const c_char,
    port: u16,
    sources: *const IosReadSource,
    count: usize,
) -> bool {
    // SAFETY: UIKit owns the layer during entry and this retain keeps it alive on the Host thread.
    let Some(layer) = (unsafe { Retained::retain(layer) }) else {
        return false;
    };

    // SAFETY: The UIKit caller owns the non-null, terminated file-system strings for this call.
    let (assets, documents) = unsafe { (CStr::from_ptr(assets), CStr::from_ptr(documents)) };
    let root = Path::new(OsStr::from_bytes(assets.to_bytes()));
    let mut mounts = Vec::with_capacity(count);
    for index in 0..count {
        // SAFETY: Each index is within the immutable borrowed table. The caller
        // keeps the strings alive while we copy them into Host-owned storage.
        let (prefix, directory) = unsafe {
            let mount = &*sources.add(index);
            (
                CStr::from_ptr(mount.prefix),
                CStr::from_ptr(mount.directory),
            )
        };
        let Ok(prefix) = prefix.to_str() else {
            return false;
        };

        mounts.push((
            prefix.to_owned(),
            root.join(OsStr::from_bytes(directory.to_bytes())),
        ));
    }

    match serve(
        mounts,
        port,
        Path::new(OsStr::from_bytes(documents.to_bytes())),
        layer,
    ) {
        Ok(()) => true,
        Err(error) => {
            eprintln!("IPP iOS Host: {error}");
            false
        }
    }
}
