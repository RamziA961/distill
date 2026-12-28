//! Checks that everything public in our library crates has a single path. With two, some code uses
//! one and some the other, and it is not clear which is meant.
//!
//! A crate can offer something at its root with `pub use`, or in a public module, but not both. It
//! also does not pass on what belongs to another of our crates.

use std::{
    fs,
    path::{Path, PathBuf},
};

/// The files with Rust code in `folder` and the folders in it.
fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

/// The re-exports in `code`, the text of a module, that give something a second path. `cargo fmt`
/// writes each `pub use` that a module has at the start of a line, and ends it with a semicolon.
fn second_paths(code: &str) -> Vec<&str> {
    let public_modules: Vec<&str> = code
        .lines()
        .filter_map(|line| line.strip_prefix("pub mod ")?.split([';', ' ']).next())
        .collect();
    code.split("\npub use ")
        .skip(1)
        .filter_map(|rest| rest.split(';').next())
        .filter(|reexport| {
            let path = reexport.trim_start_matches("crate::");
            let from = path.trim_start_matches("self::").split("::").next();
            from.is_some_and(|from| public_modules.contains(&from) || from.starts_with("distill_"))
        })
        .collect()
}

#[test]
fn everything_public_has_one_path() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates");
    let mut problems = Vec::new();
    let mut checked = 0;
    for library in fs::read_dir(crates).unwrap() {
        let mut files = Vec::new();
        sources(&library.unwrap().path().join("src"), &mut files);
        for file in files {
            let code = fs::read_to_string(&file).unwrap();
            checked += code.matches("\npub use ").count();
            for reexport in second_paths(&code) {
                problems.push(format!("{}: pub use {reexport}", file.display()));
            }
        }
    }
    assert!(
        checked > 0,
        "no re-exports were found, so nothing was checked"
    );
    assert!(
        problems.is_empty(),
        "These can already be reached in the place that they come from. Remove the `pub use`, or \
         make the module that they come from private:\n{}",
        problems.join("\n")
    );
}

#[test]
fn a_second_path_is_found() {
    let public =
        "\npub mod shapes;\nmod grid;\n\npub use grid::Grid;\npub use shapes::{Ball, Box};\n";
    assert_eq!(second_paths(public), ["shapes::{Ball, Box}"]);
    let private = public.replace("pub mod", "mod");
    assert!(second_paths(&private).is_empty());
    assert_eq!(
        second_paths("\npub use distill_core::Aabb;\n"),
        ["distill_core::Aabb"]
    );
}
