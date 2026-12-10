//! The resources: the library modules scripts import, as the app serves them, each at
//! `distill://library/<name>`.

use distill_protocol::{Library, method};
use rmcp::model::{Resource, ResourceContents};
use serde_json::json;

use crate::brp::{self, CallError};

const PREFIX: &str = "distill://library/";

fn library() -> Result<Library, CallError> {
    let library = brp::call(method::LIBRARY, json!({}))?;
    serde_json::from_value(library).map_err(|error| CallError::Broken(error.to_string()))
}

/// The library's modules. None while the app is not running: there is nothing to read.
pub fn list() -> Result<Vec<Resource>, CallError> {
    let library = match library() {
        Err(CallError::NotRunning { .. }) => return Ok(Vec::new()),
        other => other?,
    };
    Ok(library
        .modules
        .into_iter()
        .map(|module| {
            Resource::new(format!("{PREFIX}{}", module.name), module.name.clone())
                .with_title(format!("distill::{}", module.name))
                .with_description(module.description)
                .with_mime_type("text/plain")
        })
        .collect())
}

/// The module at `uri`, or why it cannot be read.
pub fn read(uri: &str) -> Result<ResourceContents, String> {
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
