//! Compile the Apple Host's WebKit adapter with the selected target SDK.
use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=src/webkit.m");
    println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");
    let target = env::var("TARGET").unwrap();
    let (sdk, platform) = match env::var("CARGO_CFG_TARGET_OS").unwrap().as_str() {
        "macos" => ("macosx", "macosx11.0"),
        "ios" if target.ends_with("-sim") || target.starts_with("x86_64") => {
            ("iphonesimulator", "ios17.0-simulator")
        }
        "ios" => ("iphoneos", "ios17.0"),
        _ => return,
    };
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => panic!("unsupported Apple Metal architecture {other}"),
    };
    let directory = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let object = directory.join("webkit.o");
    let status = Command::new("xcrun")
        .args([
            "--sdk",
            sdk,
            "clang",
            "-target",
            &format!("{arch}-apple-{platform}"),
            "-fobjc-arc",
            "-O2",
            "-Wall",
            "-Wextra",
            "-c",
            "src/webkit.m",
            "-o",
        ])
        .arg(&object)
        .status()
        .expect("run Apple clang");
    assert!(status.success(), "compile WebKit adapter");

    let status = Command::new("xcrun")
        .args(["--sdk", sdk, "libtool", "-static", "-o"])
        .arg(directory.join("libipp_webkit.a"))
        .arg(object)
        .status()
        .expect("run Apple libtool");
    assert!(status.success(), "archive WebKit adapter");
    println!("cargo:rustc-link-search=native={}", directory.display());
}
