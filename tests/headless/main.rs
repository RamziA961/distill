//! The app's commands run from the command line without a window, as a script or an agent
//! would. Each test needs a GPU and is skipped without one, unless DISTILL_REQUIRE_GPU is
//! set.

mod benchmark;
mod export;

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// Whether wgpu finds an adapter: the commands need one.
fn has_gpu() -> bool {
    use wgpu::{Instance, InstanceDescriptor, RequestAdapterOptions};

    let instance = Instance::new(InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = instance.request_adapter(&RequestAdapterOptions::default());
    match bevy::tasks::block_on(adapter) {
        Ok(_) => true,
        Err(error) if std::env::var_os("DISTILL_REQUIRE_GPU").is_none() => {
            eprintln!("No GPU adapter ({error}); skipping.");
            false
        }
        Err(error) => panic!("DISTILL_REQUIRE_GPU is set but there is no adapter: {error}"),
    }
}

/// A new empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs `distill` with `args`.
fn distill(args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>) -> Output {
    Command::new(env!("CARGO_BIN_EXE_distill"))
        .args(args)
        .env("RUST_LOG", "error")
        .output()
        .unwrap()
}

/// A file in the app's `assets/` folder.
fn asset(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join(path)
}

/// Runs `distill measure` on `file` with `request`, and reads its answer.
fn measure(file: &Path, request: &serde_json::Value) -> distill_protocol::Measurement {
    let request = request.to_string();
    let output = distill([
        OsStr::new("measure"),
        file.as_os_str(),
        OsStr::new(&request),
    ]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{}: {stderr}", file.display());
    serde_json::from_slice(&output.stdout).unwrap()
}
