//! The app's commands run from the command line with `--headless`, as a script or an agent
//! would. Each test needs a GPU, so these are built only with the `gpu-tests` feature
//! (`mise run test-gpu`).

mod benchmark;
mod blank;
mod export;
mod import;

use std::{
    ffi::OsStr,
    io::{Cursor, Read, Write},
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

/// The text in an object file: its steps, and what they start from.
const OBJECT_TEXT: &str = "object.ron";

/// Writes an object with `text` and no mesh to `path`.
fn write_object(path: &Path, text: &str) {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(OBJECT_TEXT, options).unwrap();
    zip.write_all(text.as_bytes()).unwrap();
    zip.finish().unwrap();
}

/// Writes the object in `file` to `edited`, with `from`, which its text must have, changed to
/// `to` where it is first.
fn edit_object(file: &Path, edited: &Path, from: &str, to: &str) {
    let object = std::fs::read(file).unwrap();
    let mut object = zip::ZipArchive::new(Cursor::new(object)).unwrap();
    let mut text = String::new();
    let mut entry = object.by_name(OBJECT_TEXT).unwrap();
    entry.read_to_string(&mut text).unwrap();
    drop(entry);
    assert!(text.contains(from), "{} has no {from:?}", file.display());
    write_object(edited, &text.replacen(from, to, 1));

    // Whatever else is in it, as it is.
    let edited = std::fs::File::options().read(true).write(true).open(edited);
    let mut edited = zip::ZipWriter::new_append(edited.unwrap()).unwrap();
    for i in 0..object.len() {
        let entry = object.by_index_raw(i).unwrap();
        if entry.name().unwrap() != OBJECT_TEXT {
            edited.raw_copy_file(entry).unwrap();
        }
    }
    edited.finish().unwrap();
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
