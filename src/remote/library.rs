//! The library modules that scripts can import, in the form that is useful for the author of a
//! script. They come directly from the sources of `distill_script`, so nothing is written twice.

use distill_protocol::{Library, LibraryModule, LibraryStep};
use distill_script::shaders::{LIBRARY, PACKAGE, SCRIPT_MODULES, functions, reference, summary};

use crate::object::ready_made::READY_MADE;

/// The modules with their functions, and the ready-made steps, for the MCP server to offer.
pub fn library() -> Library {
    let modules = SCRIPT_MODULES
        .iter()
        .filter_map(|name| LIBRARY.iter().find(|module| module.name == *name))
        .map(|module| {
            let functions = functions().iter();
            let names: Vec<&str> = functions
                .filter(|function| function.module == module.name)
                .map(|function| function.name.as_str())
                .collect();
            LibraryModule {
                name: module.name.to_string(),
                description: summary(module.source).unwrap_or_default(),
                reference: format!(
                    "// Import what you use: import {PACKAGE}::{}::{{{}}};\n//\n{}",
                    module.name,
                    names.join(", "),
                    reference(module),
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
