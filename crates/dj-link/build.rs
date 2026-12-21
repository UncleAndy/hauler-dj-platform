//! Build the official Ableton Link C API from the licensed SDK when the `native` feature is on.
//!
//! The SDK is not part of this repository. Its path comes from `LINK_SDK_DIR` (or the working copy
//! at `<repo>/tmp/ableton-link` for local feature builds); the standalone Asio headers come from
//! `ASIO_INCLUDE_DIR`. Both are read-only inputs: nothing from the SDK is copied into the tree.
//! Without the feature this script does nothing and the crate builds as a stub.

use std::path::{Path, PathBuf};
use std::process::Command;

fn target_var(name: &str) -> Option<String> {
    let target = std::env::var("TARGET").unwrap_or_default();
    let underscored = target.replace('-', "_");
    std::env::var(format!("{name}_{underscored}"))
        .ok()
        .or_else(|| std::env::var(name).ok())
}

fn version_namespace(asio_include: &Path) -> String {
    let version_file = asio_include.join("asio").join("version.hpp");
    let text = std::fs::read_to_string(&version_file)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", version_file.display()));
    let line = text
        .lines()
        .find(|line| line.starts_with("#define ASIO_VERSION "))
        .unwrap_or_else(|| panic!("no ASIO_VERSION in {}", version_file.display()));
    let version: u32 = line
        .split_whitespace()
        .nth(2)
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| panic!("cannot parse {line:?}"));
    format!(
        "link_asio_{}_{}_{}",
        version / 100000,
        (version / 100) % 1000,
        version % 100
    )
}

fn main() {
    println!("cargo:rerun-if-env-changed=LINK_SDK_DIR");
    println!("cargo:rerun-if-env-changed=ASIO_INCLUDE_DIR");
    println!("cargo:rerun-if-env-changed=CXX");
    if std::env::var_os("CARGO_FEATURE_NATIVE").is_none() {
        return;
    }

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let sdk = std::env::var_os("LINK_SDK_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest.join("../../tmp/ableton-link"));
    let source = sdk.join("extensions/abl_link/src/abl_link.cpp");
    assert!(
        source.exists(),
        "Ableton Link SDK not found at {}: set LINK_SDK_DIR to the licensed SDK checkout",
        sdk.display()
    );
    let asio = std::env::var_os("ASIO_INCLUDE_DIR")
        .map(PathBuf::from)
        .expect("set ASIO_INCLUDE_DIR to the standalone Asio include directory (asio.hpp)");
    assert!(
        asio.join("asio.hpp").exists(),
        "no asio.hpp in {}",
        asio.display()
    );

    println!("cargo:rerun-if-changed={}", source.display());
    println!(
        "cargo:rerun-if-changed={}",
        sdk.join("include/ableton/Link.hpp").display()
    );

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets it"));
    let compiler = target_var("CXX")
        .filter(|value| !value.is_empty())
        .or_else(|| {
            ["clang++", "c++", "g++"]
                .into_iter()
                .find(|candidate| {
                    Command::new(candidate)
                        .arg("--version")
                        .output()
                        .is_ok_and(|out| out.status.success())
                })
                .map(str::to_string)
        })
        .expect("no C++ compiler found: set CXX or put clang++ on PATH");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let platform_defs: Vec<String> = match target_os.as_str() {
        "macos" => vec![
            "-DLINK_PLATFORM_UNIX=1".into(),
            "-DLINK_PLATFORM_MACOSX=1".into(),
        ],
        "linux" | "android" => vec![
            "-DLINK_PLATFORM_UNIX=1".into(),
            "-DLINK_PLATFORM_LINUX=1".into(),
        ],
        other => panic!("the native Ableton Link build on {other} is not wired yet"),
    };
    let namespace = format!("-DASIO_VERSION_NAMESPACE={}", version_namespace(&asio));
    let object = out_dir.join("abl_link.o");
    let mut command = Command::new(&compiler);
    command
        .args(["-std=c++17", "-O2", "-fPIC", "-fvisibility=hidden"])
        .args(["-DASIO_STANDALONE=1", "-DASIO_NO_TYPEID=1"])
        .arg(&namespace)
        .args(&platform_defs)
        .arg("-I")
        .arg(sdk.join("include"))
        .arg("-I")
        .arg(sdk.join("extensions/abl_link/include"))
        .arg("-I")
        .arg(&asio)
        .arg("-c")
        .arg(&source)
        .arg("-o")
        .arg(&object);
    let status = command
        .status()
        .unwrap_or_else(|error| panic!("cannot run {compiler}: {error}"));
    assert!(
        status.success(),
        "{compiler} failed on {}",
        source.display()
    );

    let archive = out_dir.join("libabl_link.a");
    let archiver = target_var("AR").unwrap_or_else(|| "ar".to_string());
    let status = Command::new(&archiver)
        .args(["crs"])
        .arg(&archive)
        .arg(&object)
        .status()
        .expect("cannot run ar");
    assert!(status.success(), "ar failed for {}", archive.display());

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=abl_link");
    if target_os == "macos" {
        println!("cargo:rustc-link-lib=dylib=c++");
    } else {
        println!("cargo:rustc-link-lib=dylib=stdc++");
        println!("cargo:rustc-link-lib=dylib=pthread");
        println!("cargo:rustc-link-lib=dylib=atomic");
    }
}
