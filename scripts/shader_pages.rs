//! Makes a page of the Rust docs from each shader of a crate: the comment at its top, and then its
//! code. The build scripts of the crates that have shaders include this file.
//!
//! This writes the pages to files, and the crate includes those as the docs of empty modules.

use std::{env, fs, path::Path};

/// Makes a page of each shader in `folder` and the folders in it. The page of `raymarch/ray.wesl`
/// is `raymarch_ray.md`, and that of `raymarcher.frag.wesl` is `raymarcher.md`.
pub fn write(folder: &str) {
    println!("cargo::rerun-if-changed={folder}");
    write_all(Path::new(folder), "");
}

/// Makes a page of each shader in `folder`. Their names start with `prefix`.
fn write_all(folder: &Path, prefix: &str) {
    let out = env::var("OUT_DIR").expect("Cargo sets OUT_DIR");
    for entry in fs::read_dir(folder).expect("the shaders' folder can be read") {
        let path = entry.expect("the shaders' folder can be read").path();
        let file = path.file_name().expect("a file has a name");
        let file = file.to_str().expect("a shader's name is plain text");
        if path.is_dir() {
            write_all(&path, &format!("{prefix}{file}_"));
        } else if let Some(name) = file.strip_suffix(".wesl") {
            let name = name.trim_end_matches(".frag");
            let shader = fs::read_to_string(&path).expect("a shader can be read");
            let page = Path::new(&out).join(format!("{prefix}{name}.md"));
            fs::write(page, page_of(file, &shader)).expect("a page can be written");
        }
    }
}

/// The page of `shader`, which is in the file `name`. Rust's docs call it a module and link to
/// Rust code as its source, so the page says that it is a shader and has the shader's own code.
fn page_of(name: &str, shader: &str) -> String {
    let comment = top_comment(shader);
    let code: Vec<&str> = shader
        .lines()
        .skip_while(|line| line.starts_with("//"))
        .collect();
    let code = code.join("\n");
    format!(
        "**Shader:** {comment}\n<details><summary>The code of <code>{name}</code></summary>\n\n\
         ````wgsl\n{}\n````\n\n</details>\n",
        code.trim()
    )
}

/// The comment that `shader` starts with, as Markdown. Rust's docs take an indented example for
/// Rust code, so each is put in a block that says it is WGSL.
fn top_comment(shader: &str) -> String {
    let mut page = String::new();
    let mut in_example = false;
    let mut lines = shader
        .lines()
        .map_while(|line| line.strip_prefix("//"))
        .map(|line| line.strip_prefix(' ').unwrap_or(line))
        .peekable();
    while let Some(line) = lines.next() {
        let example = line.strip_prefix("    ");
        if example.is_some() && !in_example {
            page.push_str("```wgsl\n");
            in_example = true;
        }
        page.push_str(example.unwrap_or(line));
        page.push('\n');
        // An example can have blank lines in it, so it ends at the last line that is indented.
        let goes_on = lines
            .peek()
            .is_some_and(|next| next.is_empty() || next.starts_with("    "));
        if in_example && !goes_on {
            page.push_str("```\n");
            in_example = false;
        }
    }
    page
}
