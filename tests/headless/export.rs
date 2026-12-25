//! `distill export`: what it writes and prints, and how it fails.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Output,
};

use super::{asset, distill, folder};

/// Runs `distill export` on `file`, writing into `dir`.
fn export_into(file: &Path, dir: &Path, extra: &[&str]) -> Output {
    let args = ["export", "--headless"].map(OsStr::new);
    let args = args.into_iter().chain([file.as_os_str(), dir.as_os_str()]);
    distill(args.chain(extra.iter().map(OsStr::new)))
}

fn cow() -> PathBuf {
    asset("objects/cow.distill.ron")
}

#[test]
fn an_object_runs_and_its_result_is_written() {
    let dir = folder("export_writes");
    let export = dir.join("out");
    let output = export_into(&cow(), &export, &["--slices", "occupancy", "--unzipped"]);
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
    let export = folder("export_named").join("out");
    let output = export_into(&cow(), &export, &["--name", "bust"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(export.join("bust.obj").is_file());
    assert!(export.join("bust.stl").is_file());
    let one = ["--name", "one", "--format", "stl", "--slices", "occupancy"];
    let output = export_into(&cow(), &export, &one);
    let printed = String::from_utf8(output.stdout).unwrap();
    let files = [export.join("one.stl"), export.join("one_occ.zip")];
    assert_eq!(
        printed.lines().map(PathBuf::from).collect::<Vec<_>>(),
        files
    );
    let zip = std::fs::File::open(&files[1]).unwrap();
    assert!(zip::ZipArchive::new(zip).unwrap().len() >= 128);
    assert!(export.join("one.stl").is_file() && !export.join("one.obj").exists());
    let refused = export_into(&cow(), &export, &["--name", "out/bust"]);
    assert_eq!(refused.status.code(), Some(1));
}

#[test]
fn a_step_that_does_not_compile_fails_the_run_and_writes_nothing() {
    let dir = folder("export_fails");
    let text = std::fs::read_to_string(cow()).unwrap();
    let broken = text.replacen("return d - amount;", "return d - amount +;", 1);
    assert_ne!(broken, text);
    let file = dir.join("broken.distill.ron");
    std::fs::write(&file, broken).unwrap();
    let export = dir.join("out");

    let output = export_into(&file, &export, &[]);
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
    let export = folder("export_timeout").join("out");
    let output = export_into(&cow(), &export, &["--timeout", "0"]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--timeout"), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(!export.exists());
}

/// Left without `--headless`, a job on a server says what is missing.
#[cfg(target_os = "linux")]
#[test]
fn with_no_display_a_window_is_refused_and_headless_named() {
    let export = folder("export_no_display").join("out");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_distill"))
        .arg("export")
        .args([&cow(), &export])
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--headless"), "{stderr}");
    assert!(!export.exists());
}
