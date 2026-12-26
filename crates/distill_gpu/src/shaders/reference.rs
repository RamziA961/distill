//! What a script author reads about a module: its opening comment and its documented items.

/// The library modules a script may import, as `distill::<name>`.
pub const SCRIPT_MODULES: [&str; 5] = ["sdf", "space", "noise", "pattern", "script"];

/// The first paragraph of `source`'s opening comment, as one line: what the module or
/// script is for. `None` when it opens with none.
pub fn summary(source: &str) -> Option<String> {
    paragraphs(source).next()
}

/// The paragraphs of `source`'s opening comment, each as one line.
pub fn paragraphs(source: &str) -> impl Iterator<Item = String> {
    let lines = opening_comment(source);
    let paragraphs: Vec<String> = lines
        .split(|line| line.is_empty())
        .filter(|lines| !lines.is_empty())
        .map(|lines| lines.join(" "))
        .collect();
    paragraphs.into_iter()
}

/// What `source` says of its parameter `name`: the comment right above its `override`, as
/// one line. `None` when there is none.
pub fn about_parameter(source: &str, name: &str) -> Option<String> {
    let lines: Vec<&str> = source.lines().map(str::trim).collect();
    let declared = lines.iter().position(|line| {
        line.strip_prefix("override ")
            .and_then(|rest| rest.split([':', '=', ';']).next())
            .is_some_and(|declared| declared.trim() == name)
    })?;
    let first = lines[..declared]
        .iter()
        .rposition(|line| !line.starts_with("//"))
        .map_or(0, |above| above + 1);
    let comment: Vec<&str> = lines[first..declared]
        .iter()
        .map(|line| line.trim_start_matches('/').trim())
        .collect();
    (!comment.is_empty()).then(|| comment.join(" "))
}

/// `source` as a script author needs it: its opening comment, then each item documented
/// with `///`, its docs above its signature, without bodies. Items without `///` docs, such
/// as the host's bindings and helpers, are left out: `///` marks what a script may use.
pub fn reference(source: &str) -> String {
    let mut out: Vec<String> = opening_comment(source)
        .into_iter()
        .map(|line| {
            if line.is_empty() {
                "//".into()
            } else {
                format!("// {line}")
            }
        })
        .collect();
    let mut docs: Vec<&str> = Vec::new();
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.starts_with("///") {
            docs.push(trimmed);
            continue;
        }
        let is_item = ["fn ", "const ", "struct "]
            .iter()
            .any(|start| trimmed.starts_with(start));
        if is_item && !docs.is_empty() {
            let mut signature = trimmed.to_string();
            // A signature may run over several lines, up to its body or the item's end.
            while !signature.contains('{') && !signature.ends_with(';') {
                match lines.next() {
                    Some(next) => {
                        signature.push(' ');
                        signature.push_str(next.trim());
                    }
                    None => break,
                }
            }
            let signature = match signature.split_once('{') {
                Some((head, _)) => format!("{};", head.trim_end()),
                None => signature,
            };
            out.push(String::new());
            out.extend(docs.iter().map(|doc| doc.to_string()));
            out.push(signature);
        }
        docs.clear();
    }
    out.join("\n") + "\n"
}

/// The lines of the `//` comment `source` opens with, without their markers; blank comment
/// lines are empty. `///` docs are not an opening comment.
fn opening_comment(source: &str) -> Vec<&str> {
    source
        .lines()
        .map(str::trim)
        .take_while(|line| line.starts_with("//") && !line.starts_with("///"))
        .map(|line| {
            let text = line.trim_start_matches("//");
            text.strip_prefix(' ').unwrap_or(text).trim_end()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODULE: &str = "// Shapes.\n// Second line.\n//\n// More.\n\n\
        import package::x::Y;\n\n\
        @group(0) @binding(0)\nvar input: texture_3d<f32>;\n\n\
        /// A sphere.\nfn sphere(p: vec3<f32>, r: f32) -> f32 {\n    return length(p) - r;\n}\n\n\
        // The host's.\nfn hidden() {}\n\n\
        /// The most.\nconst MOST: u32 = 8u;\n";

    #[test]
    fn the_summary_is_the_opening_paragraph() {
        assert_eq!(summary(MODULE).as_deref(), Some("Shapes. Second line."));
        assert_eq!(summary("fn sdf() {}"), None);
        assert_eq!(summary("/// Docs.\nfn f() {}"), None);
    }

    #[test]
    fn a_parameter_is_told_of_by_the_comment_above_it() {
        let source = "// A script.\n\n// How big,\n// in model units.\n\
            override size: f32 = 1.0;\noverride size_y: f32 = 1.0;\n";
        let about = |name| about_parameter(source, name);
        assert_eq!(about("size").as_deref(), Some("How big, in model units."));
        assert_eq!(about("size_y"), None);
        assert_eq!(about("other"), None);
    }

    #[test]
    fn the_reference_holds_documented_items_without_bodies() {
        assert_eq!(
            reference(MODULE),
            "// Shapes.\n// Second line.\n//\n// More.\n\n\
             /// A sphere.\nfn sphere(p: vec3<f32>, r: f32) -> f32;\n\n\
             /// The most.\nconst MOST: u32 = 8u;\n"
        );
    }

    #[test]
    fn a_signature_over_several_lines_is_joined() {
        let source = "/// Joined.\nfn f(\n    a: f32,\n    b: f32,\n) -> f32 {\n    return a;\n}\n";
        assert!(reference(source).contains("fn f( a: f32, b: f32, ) -> f32;"));
    }

    /// The whole script the `script` module shows must compile, or it teaches wrong.
    #[test]
    fn the_script_guide_compiles() {
        let guide = crate::shaders::LIBRARY
            .iter()
            .find(|m| m.name == "script")
            .unwrap();
        let lines = opening_comment(guide.source);
        let start = lines
            .iter()
            .position(|l| l.starts_with("    import"))
            .unwrap();
        let end = start + lines[start..].iter().position(|l| *l == "    }").unwrap();
        let script: String = lines[start..=end]
            .iter()
            .map(|line| format!("{}\n", line.strip_prefix("    ").unwrap_or(line)))
            .collect();
        crate::Script::compile(&script).unwrap_or_else(|e| panic!("{e}\n{script}"));
    }

    #[test]
    fn every_script_module_is_in_the_library_and_documented() {
        for name in SCRIPT_MODULES {
            let module = crate::shaders::LIBRARY
                .iter()
                .find(|module| module.name == name)
                .unwrap_or_else(|| panic!("{name} is not in the library"));
            assert!(
                summary(module.source).is_some(),
                "{name} has no opening comment"
            );
            assert!(
                reference(module.source).contains("\nfn "),
                "{name} documents no function"
            );
        }
        let script = crate::shaders::LIBRARY
            .iter()
            .find(|m| m.name == "script")
            .unwrap();
        let reference = reference(script.source);
        assert!(reference.contains("fn sample_sdf(") && reference.contains("fn blur("));
        assert!(!reference.contains("@group") && !reference.contains("write_output"));
        assert!(!reference.contains("in_grid"));
    }
}
