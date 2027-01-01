//! Checks which parts of the code may use which others.

use std::collections::BTreeSet;

use super::*;

/// What a crate must do without, and why. This is also so for each of our crates that it uses.
const FORBIDDEN: [(&str, &[&str], &str); 10] = [
    ("distill_core", &["bevy", "wgpu"], NO_GPU),
    ("distill_format", &["bevy", "wgpu"], NO_GPU),
    ("distill_build", &["bevy", "wgpu"], NO_GPU),
    ("distill_script", &["bevy", "wgpu"], NO_GPU),
    ("distill_solid", &["bevy", "wgpu"], NO_GPU),
    ("distill_protocol", &["bevy", "wgpu"], NO_BEVY),
    ("distill_settings", &["bevy", "wgpu"], NO_BEVY),
    ("distill_local", &["bevy", "wgpu"], NO_BEVY),
    ("distill_mcp", &["bevy", "wgpu"], NO_BEVY),
    ("distill_gpu", &["bevy"], NO_BEVY),
];
const NO_GPU: &str = "it has to work and be tested without a GPU";
const NO_BEVY: &str = "only `distill` and `distill_bevy` should need changes for a new Bevy";

/// The crates that `manifest`, the text of a `Cargo.toml`, names as dependencies, except for those
/// that only its tests use.
fn dependencies(manifest: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut is_dependency = false;
    for line in manifest.lines() {
        if let Some(table) = line.strip_prefix('[') {
            let table = table.trim_end_matches(']');
            is_dependency = table.ends_with("dependencies")
                && !table.ends_with("dev-dependencies")
                && table != "workspace.dependencies";
        } else if is_dependency
            && !line.starts_with('#')
            && let Some((name, _)) = line.split_once('=')
        {
            // As in `glam.workspace = true`.
            let name = name.trim().split('.').next().unwrap_or_default();
            found.insert(name.to_string());
        }
    }
    found
}

/// Everything that the crate `name` depends on, also through our other crates.
fn all_dependencies(name: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut ours = vec![name.to_string()];
    while let Some(name) = ours.pop() {
        let manifest = root().join("crates").join(&name).join("Cargo.toml");
        let manifest = fs::read_to_string(&manifest)
            .unwrap_or_else(|error| panic!("{}: {error}", manifest.display()));
        for dependency in dependencies(&manifest) {
            if found.insert(dependency.clone()) && dependency.starts_with("distill_") {
                ours.push(dependency);
            }
        }
    }
    found
}

#[test]
fn crates_do_without_what_they_must() {
    for (name, forbidden, why) in FORBIDDEN {
        for dependency in all_dependencies(name) {
            // Bevy consists of many crates, such as `bevy_ecs`.
            let family = dependency.split('_').next().unwrap_or_default();
            assert!(
                !forbidden.contains(&family),
                "{name} depends on {dependency}, but {why}. Move what needs it to a crate that has \
                 it already."
            );
        }
    }
}

/// The modules of the UI that `code` uses. `main.rs` imports some of them, so they can also be
/// reached without going through `ui`.
fn uses_of_ui<'a>(code: &str, ui: &'a [String]) -> Vec<&'a str> {
    let mut words = Vec::new();
    for line in code
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
    {
        words.extend(line.split(|c: char| !c.is_alphanumeric() && !"_:".contains(c)));
    }
    let mut in_crate = false;
    let mut used = Vec::new();
    for word in words {
        // In `use crate::{ui::theme, object}`, the names follow in words of their own.
        in_crate = word == "crate::" || (in_crate && !matches!(word, "use" | "fn" | "mod"));
        let path = word.strip_prefix("crate::");
        if let Some(path) = path.or(in_crate.then_some(word)) {
            let first = path.split("::").next().unwrap_or_default();
            used.extend(ui.iter().map(String::as_str).filter(|name| *name == first));
        }
    }
    used
}

/// The UI, and the modules directly in it whose names no other module of the app has.
fn ui_modules() -> Vec<String> {
    let names = |folder: &str| -> BTreeSet<String> {
        let entries = fs::read_dir(root().join(folder)).unwrap();
        let paths = entries.map(|entry| entry.unwrap().path());
        paths
            .filter_map(|path| Some(path.file_stem()?.to_str()?.to_string()))
            .collect()
    };
    let mut modules: Vec<_> = names("src/ui").difference(&names("src")).cloned().collect();
    modules.push("ui".into());
    modules
}

#[test]
fn only_main_uses_the_ui() {
    let ui = ui_modules();
    let mut problems = Vec::new();
    for (file, code) in code_in(&["src"]) {
        let may_use_it = [
            "src/ui",
            "src/ui.rs",
            "src/ui_tests",
            "src/ui_tests.rs",
            "src/main.rs",
        ]
        .iter()
        .any(|may| file.starts_with(may));
        if !may_use_it {
            for used in uses_of_ui(&code, &ui) {
                problems.push(format!("{} uses {used}", file.display()));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "The app also runs without a window, so nothing but `main.rs` may use `src/ui`. Return what \
         the user should know, or send a message, and let the UI show it:\n{}",
        problems.join("\n")
    );
}

#[test]
fn a_use_of_the_ui_is_found() {
    let ui = ["notice".to_string(), "ui".to_string()];
    let used = |code: &str| uses_of_ui(code, &ui).len();
    assert_eq!(used("use crate::ui::theme;"), 1);
    assert_eq!(used("use crate::{\n    object,\n    ui::theme,\n};"), 1);
    assert_eq!(used("crate::notice::show();"), 1);
    assert_eq!(
        used("use bevy_egui::egui;\nfn draw(ui: &mut egui::Ui) {}"),
        0
    );
    assert_eq!(used("// See `crate::ui`."), 0);
}

#[test]
fn dependencies_are_read_from_a_manifest() {
    let manifest = "
[package]
name = \"x\"
[dependencies]
# A comment = this.
bevy_ecs = \"0.20\"
glam.workspace = true
[target.'cfg(unix)'.dependencies]
wgpu = { version = \"30\" }
[dev-dependencies]
kittest = \"0.4\"
";
    let found: Vec<_> = dependencies(manifest).into_iter().collect();
    assert_eq!(found, ["bevy_ecs", "glam", "wgpu"]);
}
