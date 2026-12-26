//! The library modules scripts import, as a script author reads them: served from
//! `distill_gpu`'s own sources, so nothing is written twice.

use distill_gpu::shaders::{LIBRARY, PACKAGE, SCRIPT_MODULES, reference, summary};
use distill_protocol::{Library, LibraryModule, LibraryStep};

use crate::ready_made::READY_MADE;

pub fn library() -> Library {
    let modules = SCRIPT_MODULES
        .iter()
        .filter_map(|name| LIBRARY.iter().find(|module| module.name == *name))
        .map(|module| {
            let reference = reference(module.source);
            LibraryModule {
                name: module.name.to_string(),
                description: summary(module.source).unwrap_or_default(),
                reference: format!(
                    "// Import what you use: import {PACKAGE}::{}::{{{}}};\n//\n{reference}",
                    module.name,
                    functions(&reference).join(", "),
                ),
            }
        })
        .collect();
    let steps = READY_MADE
        .iter()
        .map(|step| LibraryStep {
            name: step.name.to_string(),
            does: step.does(),
            when: step.when(),
        })
        .collect();
    Library { modules, steps }
}

/// The names of the functions a reference declares.
fn functions(reference: &str) -> Vec<&str> {
    reference
        .lines()
        .filter_map(|line| line.strip_prefix("fn ")?.split('(').next())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_library_serves_the_script_modules_with_their_imports() {
        let library = library();
        let names: Vec<&str> = library.modules.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, SCRIPT_MODULES);
        assert!(library.modules.iter().all(|m| !m.description.is_empty()));
        let sdf = &library.modules[0].reference;
        assert!(sdf.starts_with("// Import what you use: import distill::sdf::{sphere, box,"));
        assert!(sdf.contains("fn shell(d: f32, thickness: f32) -> f32;"));
    }
}
