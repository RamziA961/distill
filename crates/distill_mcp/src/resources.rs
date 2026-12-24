//! The resources: the modelling guides, at `distill://skill/<name>`; and the library modules scripts import, as the app serves
//! them, at `distill://library/<name>`.

use distill_protocol::{Library, method};
use rmcp::model::{Resource, ResourceContents};
use serde_json::json;

use crate::{
    brp::{self, CallError},
    guides,
};

const PREFIX: &str = "distill://library/";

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
        .collect())
}

/// The module at `uri`, or why it cannot be read.
pub fn read(uri: &str) -> Result<ResourceContents, String> {
    if let Some(name) = uri.strip_prefix(guides::PREFIX) {
        let text = guides::read(name).ok_or_else(|| format!("There is no guide {name}."))?;
        return Ok(ResourceContents::text(text, uri).with_mime_type("text/markdown"));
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
