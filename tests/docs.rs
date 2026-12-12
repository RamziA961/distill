//! The docs in `docs/` stay true to the code: every path they name exists. The change log
//! is left out: it records what was true when each change was made.

use std::{
    fs,
    path::{Path, PathBuf},
};

/// The change log, whose paths need not exist now.
const CHANGE_LOG: &str = "CHANGELOG.md";

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// Each doc in `docs/`, with its text.
fn docs() -> Vec<(PathBuf, String)> {
    let mut docs: Vec<_> = fs::read_dir(root().join("docs"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
        .filter(|path| !path.ends_with(CHANGE_LOG))
        .map(|path| {
            let text = fs::read_to_string(&path).unwrap();
            (path, text)
        })
        .collect();
    docs.sort();
    docs
}

/// Every `code span` in `text`.
fn code_spans(text: &str) -> impl Iterator<Item = &str> {
    text.split('`').skip(1).step_by(2)
}

/// Whether a code span is a path from the repository's root, rather than a pattern, a
/// placeholder or a path relative to something else.
fn is_repo_path(span: &str) -> bool {
    const ROOTS: [&str; 6] = ["src/", "crates/", "assets/", "docs/", "scripts/", "tests/"];
    const FILES: [&str; 3] = [".mcp.json", "mise.toml", "Cargo.toml"];
    let placeholder = span.contains(['*', '<', ' ']) || span.contains("NNN");
    !placeholder && (ROOTS.iter().any(|root| span.starts_with(root)) || FILES.contains(&span))
}

#[test]
fn every_path_the_docs_name_exists() {
    let mut missing = Vec::new();
    for (doc, text) in docs() {
        for span in code_spans(&text).filter(|span| is_repo_path(span)) {
            if !root().join(span).exists() {
                missing.push(format!("{}: {span}", doc.display()));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "paths that do not exist:\n{}",
        missing.join("\n")
    );
}
