//! `distill run`: the app run from the command line without a window, as a script or an
//! agent would. Each test needs a GPU and is skipped without one.

use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// Whether wgpu finds an adapter: the run needs one.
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

/// Runs `distill run` on `file`, writing into `export`.
fn run(file: &Path, export: &Path, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_distill"))
        .arg("run")
        .arg(file)
        .arg("--export")
        .arg(export)
        .args(extra)
        .env("RUST_LOG", "error")
        .output()
        .unwrap()
}

fn cow() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/objects/cow.distill.ron")
}

#[test]
fn an_object_runs_and_its_result_is_written() {
    if !has_gpu() {
        return;
    }
    let dir = folder("run_writes");
    let export = dir.join("out");
    let output = run(&cow(), &export, &["--slices", "occupancy"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");

    let printed: Vec<PathBuf> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(PathBuf::from)
        .collect();
    let mesh: Vec<_> = printed.iter().filter(|path| path.is_file()).collect();
    // Named after the object.
    assert_eq!(mesh, [&export.join("cow.obj"), &export.join("cow.stl")]);
    let obj = std::fs::read_to_string(mesh[0]).unwrap();
    assert!(obj.lines().filter(|line| line.starts_with("f ")).count() > 1000);
    // The slices' folder, a PNG for each layer.
    assert!(printed.contains(&export), "{printed:?}");
    let slices = std::fs::read_dir(&export)
        .unwrap()
        .filter(|entry| entry.as_ref().unwrap().path().extension() == Some("png".as_ref()))
        .count();
    assert!(slices >= 128, "{slices} slices");
    assert!(export.join("cow_occ_000.png").is_file());
}

#[test]
fn the_files_take_the_name_given() {
    if !has_gpu() {
        return;
    }
    let export = folder("run_named").join("out");
    let output = run(&cow(), &export, &["--name", "bust"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(export.join("bust.obj").is_file());
    assert!(export.join("bust.stl").is_file());
    let refused = run(&cow(), &export, &["--name", "out/bust"]);
    assert_eq!(refused.status.code(), Some(1));
}

#[test]
fn a_step_that_does_not_compile_fails_the_run_and_writes_nothing() {
    if !has_gpu() {
        return;
    }
    let dir = folder("run_fails");
    let text = std::fs::read_to_string(cow()).unwrap();
    let broken = text.replacen("return d - amount;", "return d - amount +;", 1);
    assert_ne!(broken, text);
    let file = dir.join("broken.distill.ron");
    std::fs::write(&file, broken).unwrap();
    let export = dir.join("out");

    let output = run(&file, &export, &[]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Step 1 (grow) does not compile"),
        "{stderr}"
    );
    assert!(output.stdout.is_empty());
    assert!(!export.exists());
}

#[test]
fn a_run_out_of_time_fails_and_writes_nothing() {
    if !has_gpu() {
        return;
    }
    let export = folder("run_timeout").join("out");
    let output = run(&cow(), &export, &["--timeout", "0"]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--timeout"), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(!export.exists());
}
