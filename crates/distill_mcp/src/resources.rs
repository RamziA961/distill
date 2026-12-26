//! The pages an agent reads: the modelling guides, at `distill://skill/<name>`, and the library
//! modules scripts import, as the app serves them, at `distill://library/<name>`. They are
//! resources, and the `guide` tool gives the same ones to agents whose client has no way to
//! read a resource.

use distill_protocol::{Library, LibraryStep, method};
use rmcp::model::{Resource, ResourceContents};
use serde_json::json;

use crate::{
    brp::{self, CallError},
    guides,
};

const PREFIX: &str = "distill://library/";
/// The page of ready-made steps.
const STEPS: &str = "distill://library/steps";

fn guides() -> impl Iterator<Item = Resource> {
    guides::all().map(|guide| {
        Resource::new(format!("{}{}", guides::PREFIX, guide.name), guide.name)
            .with_title(guide.title)
            .with_description(guide.description)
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
        .chain([Resource::new(STEPS, "steps")
            .with_title("Ready-made steps")
            .with_description("The steps that come ready made, to add by name with add_step.")
            .with_mime_type("text/plain")])
        .collect())
}

/// The page at `uri` as a resource, or why it cannot be read.
pub fn read(uri: &str) -> Result<ResourceContents, String> {
    let kind = match uri.starts_with(guides::PREFIX) {
        true => "text/markdown",
        false => "text/plain",
    };
    Ok(ResourceContents::text(page(uri)?, uri).with_mime_type(kind))
}

/// The text of the page at `uri`, or why it cannot be read.
pub fn page(uri: &str) -> Result<String, String> {
    if let Some(name) = uri.strip_prefix(guides::PREFIX) {
        return guides::read(name).ok_or_else(|| format!("There is no guide {name}."));
    }
    let name = uri
        .strip_prefix(PREFIX)
        .ok_or_else(|| format!("There is no page {uri}."))?;
    let library = library().map_err(|error| error.to_string())?;
    if uri == STEPS {
        return Ok(steps(&library.steps));
    }
    library
        .modules
        .into_iter()
        .find(|module| module.name == name)
        .map(|module| module.reference)
        .ok_or_else(|| format!("There is no library module {name}."))
}

/// The page listing `steps`.
fn steps(steps: &[LibraryStep]) -> String {
    let mut page = String::from(
        "Steps that come ready made. Add one with add_step and its name as `ready_made`; its \
         values, which `status` then lists, start at sizes and places that suit the model.\n",
    );
    for LibraryStep { name, does, when } in steps {
        page.push_str(&format!("\n{name}: {does} {when}\n"));
    }
    page
}

#[cfg(test)]
mod tests {
    use super::*;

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
