//! Checks that the README and the docs in `docs/` match the code and each other. Every path that
//! they mention must exist, and every link between them must lead somewhere. The paths in the
//! change log are not checked, because it describes the state at the time of each change.

use std::{
    fs,
    path::{Path, PathBuf},
};

/// The change log. The paths in it do not have to exist any more.
const CHANGE_LOG: &str = "CHANGELOG.md";

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The README, and each doc in `docs/` and its folders, with its text.
fn docs() -> Vec<(PathBuf, String)> {
    let mut docs = vec![root().join("README.md")];
    let mut folders = vec![root().join("docs")];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "md") {
                docs.push(path);
            }
        }
    }
    docs.sort();
    docs.into_iter()
        .map(|path| {
            let text = fs::read_to_string(&path).unwrap();
            (path, text)
        })
        .collect()
}

/// Every `code span` in `text`.
fn code_spans(text: &str) -> impl Iterator<Item = &str> {
    text.split('`').skip(1).step_by(2)
}

/// Whether a code span is a path from the root of the repository. It could also be a pattern, a
/// placeholder, or a path that is relative to something else.
fn is_repo_path(span: &str) -> bool {
    const ROOTS: [&str; 6] = ["src/", "crates/", "assets/", "docs/", "scripts/", "tests/"];
    const FILES: [&str; 3] = [".mcp.json", "mise.toml", "Cargo.toml"];
    let placeholder = span.contains(['*', '<', ' ']) || span.contains("NNN");
    !placeholder && (ROOTS.iter().any(|root| span.starts_with(root)) || FILES.contains(&span))
}

/// The target of each Markdown link in `text`, except for links to the web.
fn links(text: &str) -> impl Iterator<Item = &str> {
    text.split("](")
        .skip(1)
        .filter_map(|rest| rest.split_once(')'))
        .map(|(target, _)| target)
        .filter(|target| !target.starts_with("http"))
}

/// The anchor that GitHub creates for each heading of `text`.
fn anchors(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| line.starts_with('#'))
        .map(|line| {
            line.trim_start_matches('#')
                .trim()
                .to_lowercase()
                .chars()
                .filter(|&c| c.is_alphanumeric() || c == ' ' || c == '-')
                .map(|c| if c == ' ' { '-' } else { c })
                .collect()
        })
        .collect()
}

#[test]
fn every_link_between_the_docs_leads_somewhere() {
    let mut broken = Vec::new();
    for (doc, text) in docs() {
        for link in links(&text) {
            let (path, anchor) = link.split_once('#').unwrap_or((link, ""));
            let target = if path.is_empty() {
                doc.clone()
            } else {
                doc.parent().unwrap().join(path)
            };
            let leads = target.exists()
                && (anchor.is_empty()
                    || anchors(&fs::read_to_string(&target).unwrap())
                        .iter()
                        .any(|heading| heading == anchor));
            if !leads {
                broken.push(format!("{}: {link}", doc.display()));
            }
        }
    }
    assert!(
        broken.is_empty(),
        "links that lead nowhere:\n{}",
        broken.join("\n")
    );
}

#[test]
fn every_path_the_docs_name_exists() {
    let mut missing = Vec::new();
    for (doc, text) in docs() {
        if doc.ends_with(CHANGE_LOG) {
            continue;
        }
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
