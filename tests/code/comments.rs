//! Checks that a reader is told what things are for. Every file starts with a comment on what it is
//! for, and each public type and function has a comment. Constants, fields and the variants of enums
//! do not need one, because names such as `min` often say enough.

use super::*;

const NEED_COMMENTS: [&str; 5] = ["fn", "struct", "enum", "trait", "type"];

/// The name of the public item that `line` starts, if it needs a comment. `new` does not, as its type
/// says what it makes.
fn public_item(line: &str) -> Option<&str> {
    let mut words = line.trim_start().strip_prefix("pub ")?.split(' ');
    let mut kind = words.next()?;
    let mut name = words.next()?;
    // As in `pub const fn`, `pub async fn` or `pub unsafe fn`.
    while matches!(kind, "const" | "async" | "unsafe") {
        (kind, name) = (name, words.next()?);
    }
    let end = |c: char| !c.is_alphanumeric() && c != '_';
    let name = name.split(end).next()?;
    (NEED_COMMENTS.contains(&kind) && name != "new").then_some(name)
}

/// The public items in `code` that have no comment above them, with the numbers of their lines. The
/// tests at the end of the file are not checked.
fn without_comment(code: &str) -> Vec<(usize, &str)> {
    let mut missing = Vec::new();
    let mut has_comment = false;
    // How many brackets of an attribute are still open.
    let mut open = 0;
    let code = code
        .split("\n#[cfg(test)]\nmod tests {")
        .next()
        .unwrap_or_default();
    for (index, line) in code.lines().enumerate() {
        let text = line.trim_start();
        if open > 0 || text.starts_with("#[") {
            open += text.matches('[').count() as i32 - text.matches(']').count() as i32;
        } else if text.starts_with("///") {
            has_comment = true;
        } else if !text.starts_with("//") {
            if let Some(name) = public_item(line).filter(|_| !has_comment) {
                missing.push((index + 1, name));
            }
            has_comment = false;
        }
    }
    missing
}

#[test]
fn public_types_and_functions_have_a_comment() {
    let mut problems = Vec::new();
    for (file, code) in code_in(&["src", "crates"]) {
        for (line, name) in without_comment(&code) {
            problems.push(format!("{}:{line}: {name}", file.display()));
        }
    }
    assert!(
        problems.is_empty(),
        "Say above each of these what it is for, in words that someone new to the code knows:\n{}",
        problems.join("\n")
    );
}

#[test]
fn every_file_says_what_it_is_for() {
    let silent: Vec<_> = (code_in(&["src", "crates", "tests"]).into_iter())
        .filter(|(_, code)| !code.starts_with("//!"))
        .map(|(file, _)| file.display().to_string())
        .collect();
    assert!(
        silent.is_empty(),
        "Start each of these files with a `//!` comment that says what it is for:\n{}",
        silent.join("\n")
    );
}

/// The comment is also the shader's page in the Rust docs.
#[test]
fn every_shader_says_what_it_is_for() {
    let silent: Vec<_> = (files_in(&["crates"], "wesl").into_iter())
        .filter(|(_, code)| !code.starts_with("// "))
        .map(|(file, _)| file.display().to_string())
        .collect();
    assert!(
        silent.is_empty(),
        "Start each of these shaders with a comment that says what it is for:\n{}",
        silent.join("\n")
    );
}

#[test]
fn a_missing_comment_is_found() {
    let code = "
/// Has one.
// A note on the attribute.
#[derive(
    Debug,
)]
pub struct Told {
    pub min: f32,
}

#[derive(Debug)]
pub struct Untold;

impl Told {
    pub fn new() {}
    pub const fn silent(&self) {}
    pub(crate) fn inner(&self) {}
}
pub const MOST: u32 = 1;
";
    let names: Vec<_> = without_comment(code)
        .into_iter()
        .map(|(_, name)| name)
        .collect();
    assert_eq!(names, ["Untold", "silent"]);
}
