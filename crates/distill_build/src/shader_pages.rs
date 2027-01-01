//! Gives each shader of a crate a page in the Rust docs.
//!
//! Much of what distill does happens in shaders, but Rust's docs only cover Rust code. With this,
//! a shader can be read about there too. Its page has the comment at the top of the shader, which
//! says how it works, and then its code.
//!
//! Every shader in the crate's folder gets a page, so start each with a comment that says what it
//! does.
//!
//! # How it works
//!
//! Only a Rust item can have a page. The crate's `build.rs` therefore calls [`write()`], which saves
//! a file of Rust code with an empty module for each shader, which has the page as its docs:
//!
//! ```no_run
//! distill_build::shader_pages::write("src/shaders");
//! ```
//!
//! The crate includes that file where the pages should be. The modules only exist while the docs are
//! built:
//!
//! ```ignore
//! include!(concat!(env!("OUT_DIR"), "/shader_pages.rs"));
//! ```

use std::{env, fs, path::Path};

/// Saves a page for each shader in `folder`, and in the folders inside it. Call this from a build
/// script.
///
/// `folder` is relative to the crate. The pages go to `shader_pages.rs`, in the folder that Cargo
/// gives the build script for its files, `OUT_DIR`. They are named after the shaders:
///
/// | Shader | Page |
/// | --- | --- |
/// | `sparse.wesl` | `sparse` |
/// | `raymarcher.frag.wesl` | `raymarcher` |
/// | `raymarch/ray.wesl` | `raymarch_ray` |
///
/// # Panics
///
/// If a shader cannot be read or the pages cannot be saved, which stops the build.
pub fn write(folder: &str) {
    println!("cargo::rerun-if-changed={folder}");
    let mut modules = Vec::new();
    add_modules(Path::new(folder), "", &mut modules);
    // The system lists the files in any order.
    modules.sort();
    let out = env::var("OUT_DIR").expect("Cargo sets OUT_DIR");
    let file = Path::new(&out).join("shader_pages.rs");
    fs::write(file, modules.concat()).expect("the pages can be written");
}

/// Adds a module to `modules` for each shader in `folder`. Their names start with `prefix`.
fn add_modules(folder: &Path, prefix: &str, modules: &mut Vec<String>) {
    for entry in fs::read_dir(folder).expect("the shaders' folder can be read") {
        let path = entry.expect("the shaders' folder can be read").path();
        let file = path.file_name().expect("a file has a name");
        let file = file.to_str().expect("a shader's name is plain text");
        if path.is_dir() {
            add_modules(&path, &format!("{prefix}{file}_"), modules);
        } else if let Some(name) = file.strip_suffix(".wesl") {
            let name = name.trim_end_matches(".frag");
            let shader = fs::read_to_string(&path).expect("a shader can be read");
            modules.push(module(&format!("{prefix}{name}"), &page_of(file, &shader)));
        }
    }
}

/// The code of an empty module that has `page` as its docs.
fn module(name: &str, page: &str) -> String {
    format!("#[cfg(doc)]\n#[doc = {page:?}]\npub mod {name} {{}}\n")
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
        // An example can have blank lines in it, so only a line of text or the end of the
        // comment ends it.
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

#[cfg(test)]
mod tests {
    use super::{module, page_of};

    #[test]
    fn a_page_has_the_comment_and_then_the_code() {
        let page = page_of(
            "ball.wesl",
            "// A ball.\n//\n// It is round.\n\nfn ball() {}\n",
        );
        assert_eq!(
            page,
            "**Shader:** A ball.\n\nIt is round.\n\n\
             <details><summary>The code of <code>ball.wesl</code></summary>\n\n\
             ````wgsl\nfn ball() {}\n````\n\n</details>\n"
        );
    }

    #[test]
    fn a_module_has_the_page_as_its_docs() {
        assert_eq!(
            module("ball", "A \"ball\".\n"),
            "#[cfg(doc)]\n#[doc = \"A \\\"ball\\\".\\n\"]\npub mod ball {}\n"
        );
    }

    #[test]
    fn an_indented_example_is_marked_as_wgsl() {
        let shader =
            "// Use it:\n//\n//     let a = 1;\n//\n//     let b = 2;\n//\n// Then stop.\n";
        let page = page_of("ball.wesl", shader);
        let example = "Use it:\n\n```wgsl\nlet a = 1;\n\nlet b = 2;\n\n```\nThen stop.\n";
        assert!(page.contains(example), "{page}");
    }
}
