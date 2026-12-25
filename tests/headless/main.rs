//! The app's commands run from the command line with `--headless`, as a script or an agent
//! would. Each test needs a GPU, so these are built only with the `gpu-tests` feature
//! (`mise run test-gpu`).

mod benchmark;
mod blank;
mod export;
mod import;

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// A new empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs `distill` with `args`, logging errors alone unless `DISTILL_TEST_LOG` asks for
/// more, as `RUST_LOG` would: not `RUST_LOG` itself, which `mise.toml` sets for every
/// command.
fn distill(args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>) -> Output {
    Command::new(env!("CARGO_BIN_EXE_distill"))
        .args(args)
        .env(
            "RUST_LOG",
            std::env::var("DISTILL_TEST_LOG").unwrap_or_else(|_| "error".into()),
        )
        .output()
        .unwrap()
}

/// A file in the app's `assets/` folder.
fn asset(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join(path)
}

/// Runs `distill measure` on `file` with the flags `asked`, and reads its answer.
fn measure(file: &Path, asked: &[String]) -> distill_protocol::Measurement {
    let args = [
        OsStr::new("measure"),
        OsStr::new("--headless"),
        file.as_os_str(),
    ];
    let output = distill(args.into_iter().chain(asked.iter().map(OsStr::new)));
    let stderr = String::from_utf8_lossy(&output.stderr);
    // Its logs, shown with the test's output: on failure, or with `--nocapture`.
    eprint!("{stderr}");
    assert!(output.status.success(), "{}: {stderr}", file.display());
    serde_json::from_slice(&output.stdout).unwrap()
}
