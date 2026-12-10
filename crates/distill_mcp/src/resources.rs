//! The resources: the modelling guides, built into this server from `skill/`, at
//! `distill://skill/<name>`; and the library modules scripts import, as the app serves
//! them, at `distill://library/<name>`.

use distill_protocol::{Library, method};
use rmcp::model::{Resource, ResourceContents};
use serde_json::json;

use crate::brp::{self, CallError};

const PREFIX: &str = "distill://library/";

/// The modelling guides: the judgement no tool or library reference gives. Name, title,
/// description and text.
const GUIDES: [(&str, &str, &str, &str); 2] = [
    (
        "modelling",
        "Modelling with distill",
        "How to model: the working loop, planning a pipeline of steps, the two ways to change a \
         model, which steps to run in which order, choosing sizes, and what to do when a \
         result looks wrong. Read it before modelling.",
        include_str!("../skill/modelling.md"),
    ),
    (
        "recipes",
        "Modelling recipes",
        "Common objects worked through as pipelines: a closed hollow with openings, a vase, a \
         model on a plinth, a symmetric or twisted model, patterns of holes, loops, rough \
         surfaces.",
        include_str!("../skill/recipes.md"),
    ),
];

const GUIDE_PREFIX: &str = "distill://skill/";

fn guides() -> impl Iterator<Item = Resource> {
    GUIDES.iter().map(|(name, title, description, _)| {
        Resource::new(format!("{GUIDE_PREFIX}{name}"), *name)
            .with_title(*title)
            .with_description(*description)
            .with_mime_type("text/markdown")
    })
}

fn library() -> Result<Library, CallError> {
    let library = brp::call(method::LIBRARY, json!({}))?;
    serde_json::from_value(library).map_err(|error| CallError::Broken(error.to_string()))
}

/// The guides, and the library's modules, which are left out while the app is not running:
/// there is nothing to read them from.
pub fn list() -> Result<Vec<Resource>, CallError> {
    let library = match library() {
        Err(CallError::NotRunning { .. }) => return Ok(guides().collect()),
        other => other?,
    };
    Ok(guides()
        .chain(library.modules.into_iter().map(|module| {
            Resource::new(format!("{PREFIX}{}", module.name), module.name.clone())
                .with_title(format!("distill::{}", module.name))
                .with_description(module.description)
                .with_mime_type("text/plain")
        }))
        .collect())
}

/// The module at `uri`, or why it cannot be read.
pub fn read(uri: &str) -> Result<ResourceContents, String> {
    if let Some(name) = uri.strip_prefix(GUIDE_PREFIX) {
        let (.., text) = GUIDES
            .iter()
            .find(|(given, ..)| *given == name)
            .ok_or_else(|| format!("There is no guide {name}."))?;
        return Ok(ResourceContents::text(*text, uri).with_mime_type("text/markdown"));
    }
    let name = uri
        .strip_prefix(PREFIX)
        .ok_or_else(|| format!("There is no resource {uri}."))?;
    let library = library().map_err(|error| error.to_string())?;
    let module = library
        .modules
        .into_iter()
        .find(|module| module.name == name)
        .ok_or_else(|| format!("There is no library module {name}."))?;
    Ok(ResourceContents::text(module.reference, uri))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The guides point at each other and at the library by URI; each must be one served.
    #[test]
    fn the_guides_link_only_to_resources_that_exist() {
        let guides: Vec<String> = GUIDES
            .iter()
            .map(|(name, ..)| format!("{GUIDE_PREFIX}{name}"))
            .collect();
        for (name, .., text) in GUIDES {
            assert!(text.starts_with("# "), "{name} has no title");
            for uri in text
                .split('`')
                .filter(|part| part.starts_with(GUIDE_PREFIX))
            {
                assert!(
                    guides.iter().any(|guide| guide == uri),
                    "{name} links to {uri}"
                );
            }
        }
    }

    #[test]
    fn a_guide_is_read_without_the_app() {
        let modelling = read("distill://skill/modelling").unwrap();
        let ResourceContents::TextResourceContents { text, .. } = modelling else {
            panic!("not text");
        };
        assert!(text.contains("## The loop"));
        assert!(read("distill://skill/nope").is_err());
    }
}
