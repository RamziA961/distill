//! Runs the app's commands from the command line with `--headless`, as a script or an agent
//! would. Every test needs a GPU, so these are only built with the `gpu-tests` feature (`mise
//! run test-gpu`).

mod benchmark;
mod blank;
mod export;
mod import;
mod mesh;
// Other builds do not offer them.
#[cfg(feature = "distill-dev")]
mod sharp_edges;

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use distill_core::object::{ObjectFile, StepFile};

/// A new empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The app's program. CI builds the tests on one machine and runs them on others, where the
/// program is in another place. There, cargo-nextest says where it is.
fn program() -> std::ffi::OsString {
    std::env::var_os("NEXTEST_BIN_EXE_distill")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_distill").into())
}

/// Runs `distill` with `args`. It only logs errors, unless `DISTILL_TEST_LOG` asks for more, in
/// the same way as `RUST_LOG` would. `RUST_LOG` itself is not used, because `mise.toml` sets it
/// for every command.
fn distill(args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>) -> Output {
    Command::new(program())
        .args(args)
        .env(
            "RUST_LOG",
            std::env::var("DISTILL_TEST_LOG").unwrap_or_else(|_| "error".into()),
        )
        .output()
        .unwrap()
}

/// Writes the object in `file` to `edited`, with its steps changed by `change`.
fn edit_steps(file: &Path, edited: &Path, change: impl FnOnce(&mut [StepFile])) {
    let mut object = ObjectFile::read(&std::fs::read(file).unwrap()).unwrap();
    change(&mut object.pipeline.steps);
    std::fs::write(edited, object.write().unwrap()).unwrap();
}

/// A file in the app's `assets/` folder.
fn asset(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join(path)
}

/// Runs `distill measure` on `file` with the flags in `asked`, and reads its answer.
fn measure(file: &Path, asked: &[String]) -> distill_protocol::Measurement {
    let args = [
        OsStr::new("measure"),
        OsStr::new("--headless"),
        file.as_os_str(),
    ];
    let output = distill(args.into_iter().chain(asked.iter().map(OsStr::new)));
    let stderr = String::from_utf8_lossy(&output.stderr);
    // Print the logs, which are shown with the output of the test if it fails, or with
    // `--nocapture`.
    eprint!("{stderr}");
    assert!(output.status.success(), "{}: {stderr}", file.display());
    serde_json::from_slice(&output.stdout).unwrap()
}
