//! Real independent C implementations exercise loading, replacement and recovery.

#![cfg(unix)]

use super::NativeResourceProvider;
use ipp_core::services::io::{IoReadOptions, IoSource};
use ipp_host_session::services::task_scheduler::TaskSchedulerService;
use std::{
    fs,
    num::NonZeroUsize,
    path::{Path, PathBuf},
    process::Command,
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root =
            std::env::temp_dir().join(format!("ipp-provider-fixture-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn build(&self, marker: &str, version: u32) -> PathBuf {
        let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let library = self.0.join("provider.so");
        let output = Command::new("cc")
            .arg(if cfg!(target_os = "macos") {
                "-dynamiclib"
            } else {
                "-shared"
            })
            .args(["-fPIC", "-Wall", "-Werror"])
            .arg(format!("-DMARKER=\"{marker}\""))
            .arg(format!("-DPROVIDER_VERSION={version}"))
            .arg(format!("-DNULL_GENERATE={}", u32::from(marker == "null")))
            .arg("-I")
            .arg(crate_root.join("../ipp-resource-provider/include"))
            .arg(crate_root.join("tests/fixtures/resource_provider.c"))
            .arg("-o")
            .arg(&library)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        library
    }

    fn publish(&self, revision: &str, library: &Path, input: &[u8]) {
        let data = self.0.join(format!("{revision}.bin"));
        fs::write(&data, input).unwrap();
        fs::write(
            self.0.join(format!("{revision}.provider")),
            format!("{}\n{}\n", library.display(), data.display()),
        )
        .unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn read(
    source: &mut NativeResourceProvider,
    path: &str,
    recovery: bool,
) -> Result<Vec<u8>, String> {
    futures_lite::future::block_on(async {
        let mut reader = source
            .open_read(
                path,
                IoReadOptions {
                    max_bytes: None,
                    recovery,
                },
            )
            .await?;
        let window = reader.read(NonZeroUsize::new(1).unwrap()).await?;
        assert!(window.is_final());
        Ok(window.bytes().to_vec())
    })
}

#[test]
fn native_library_revisions_are_lazy_atomic_and_recoverable_after_replacement() {
    let fixture = Fixture::new();
    let tasks = TaskSchedulerService::new();
    let mut source =
        NativeResourceProvider::new("generated://", &fixture.0, tasks.schedulers().io()).unwrap();
    // Construction did not load a library; publish the first one afterwards.
    let library = fixture.build("first", 1);
    fixture.publish("v1", &library, b"original definition");
    assert_eq!(
        read(&mut source, "generated://v1/-/mesh", false).unwrap(),
        b"first"
    );
    assert_eq!(
        read(&mut source, "generated://v1/-/input", false).unwrap(),
        b"original definition"
    );
    assert_eq!(
        read(&mut source, "generated://v1/-/textures/肌+normal", false).unwrap(),
        b"original definition"
    );
    let mut reader = futures_lite::future::block_on(source.open_read(
        "generated://v1/-/mesh",
        IoReadOptions {
            max_bytes: None,
            recovery: false,
        },
    ))
    .unwrap();

    // Rebuild exactly the same source path, publish a new revision, and corrupt
    // the old manifest. Captured source identity must still reproduce its bytes.
    fixture.build("second", 1);
    fixture.publish("v2", &library, b"new definition");
    fs::write(fixture.0.join("v1.provider"), "no longer valid").unwrap();
    assert_eq!(
        read(&mut source, "generated://v2/-/mesh", false).unwrap(),
        b"second"
    );
    source.set_cache_budget(0);
    assert_eq!(
        read(&mut source, "generated://v1/-/mesh", true).unwrap(),
        b"first"
    );
    assert_eq!(
        read(&mut source, "generated://v1/-/input", true).unwrap(),
        b"original definition"
    );
    assert_eq!(
        read(&mut source, "generated://v2/-/input", true).unwrap(),
        b"new definition"
    );

    fixture.build("incompatible", 42);
    fixture.publish("bad", &library, b"bad definition");
    assert!(
        read(&mut source, "generated://bad/-/mesh", false)
            .unwrap_err()
            .contains("ABI")
    );
    fixture.build("null", 1);
    fixture.publish("null", &library, b"invalid function");
    assert!(
        read(&mut source, "generated://null/-/mesh", false)
            .unwrap_err()
            .contains("generate function")
    );
    assert_eq!(
        read(&mut source, "generated://v2/-/mesh", true).unwrap(),
        b"second"
    );
    assert!(read(&mut source, "generated://v2/fail/mesh", false).is_err());
    assert!(read(&mut source, "generated://v2/duplicate/mesh", false).is_err());
    assert!(read(&mut source, "generated://../-/mesh", false).is_err());
    assert!(read(&mut source, "generated://v2/-/../mesh", false).is_err());
    assert!(read(&mut source, "generated://unknown/-/mesh", true).is_err());
    drop(source);
    // A reader owns copied bytes; its library and source can already be gone.
    let bytes = futures_lite::future::block_on(reader.read(NonZeroUsize::new(1).unwrap())).unwrap();
    assert_eq!(bytes.bytes(), b"first");
}
