//! Checks how our own code is put together, by reading it as text. These are rules that the compiler
//! does not know. If one of them no longer suits the code, change it here and in
//! `docs/ARCHITECTURE.md`, and say why in the pull request.

mod boundaries;
mod comments;
mod public_paths;

use std::{
    fs,
    path::{Path, PathBuf},
};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The Rust files in `folders`: see [`files_in`].
fn code_in(folders: &[&str]) -> Vec<(PathBuf, String)> {
    files_in(folders, "rs")
}

/// Every file with the extension `kind` in `folders` and the folders in them, except for tests in
/// folders of their own. Each comes with its path from the repo's folder, and its code.
fn files_in(folders: &[&str], kind: &str) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut folders: Vec<PathBuf> = folders.iter().map(|folder| root().join(folder)).collect();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if !path.ends_with("tests") {
                    folders.push(path);
                }
            } else if path.extension().is_some_and(|extension| extension == kind) {
                let code = fs::read_to_string(&path).unwrap();
                found.push((path.strip_prefix(root()).unwrap().to_path_buf(), code));
            }
        }
    }
    assert!(
        !found.is_empty(),
        "no code was found, so nothing is checked"
    );
    found.sort();
    found
}
