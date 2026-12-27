//! Optional native browser engine. Platform objects never enter World state.

#[cfg(target_os = "macos")]
mod provider;
#[cfg(target_os = "macos")]
pub(crate) use provider::CefProvider;

/// Explicit installation and permitted local page root, supplied by the launcher.
#[cfg_attr(
    not(target_os = "macos"),
    expect(
        dead_code,
        reason = "The GLES host rejects CEF setup before reading the paths on this platform"
    )
)]
pub(crate) struct CefSetup {
    pub engine: std::path::PathBuf,
    pub root: std::path::PathBuf,
}
