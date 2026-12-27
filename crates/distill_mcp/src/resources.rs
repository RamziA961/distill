//! The pages that an agent reads: the modelling guides, at `distill://skill/<name>`, and the
//! library modules that scripts import, at `distill://library/<name>`.
//! They are served as resources. The `guide` tool gives the same pages to agents whose client
//! cannot read resources.

use distill_protocol::{Library, LibraryStep};
use rmcp::model::{Resource, ResourceContents};

use crate::guides;

const PREFIX: &str = "distill://library/";
/// The address of the page of ready-made steps.
const STEPS: &str = "distill://library/steps";

fn guides() -> impl Iterator<Item = Resource> {
    guides::all().map(|guide| {
        Resource::new(format!("{}{}", guides::PREFIX, guide.name), guide.name)
            .with_title(guide.title)
            .with_description(guide.description)
            .with_mime_type("text/markdown")
    })
}

/// The guides and the modules of `library`.
pub fn list(library: &Library) -> Vec<Resource> {
    guides()
        .chain(library.modules.iter().map(|module| {
            Resource::new(format!("{PREFIX}{}", module.name), module.name.clone())
                .with_title(format!("distill::{}", module.name))
                .with_description(module.description.clone())
                .with_mime_type("text/plain")
        }))
        .chain([Resource::new(STEPS, "steps")
            .with_title("Ready-made steps")
            .with_description("The steps that come ready made, to add by name with add_step.")
            .with_mime_type("text/plain")])
        .collect()
}

/// The page at `uri` as a resource, or the reason it cannot be read.
pub fn read(library: &Library, uri: &str) -> Result<ResourceContents, String> {
    let kind = match uri.starts_with(guides::PREFIX) {
        true => "text/markdown",
        false => "text/plain",
    };
    Ok(ResourceContents::text(page(library, uri)?, uri).with_mime_type(kind))
}

/// The text of the page at `uri`, or the reason it cannot be read.
pub fn page(library: &Library, uri: &str) -> Result<String, String> {
    if let Some(name) = uri.strip_prefix(guides::PREFIX) {
        return guides::read(name).ok_or_else(|| format!("There is no guide {name}."));
    }
    let name = uri
        .strip_prefix(PREFIX)
        .ok_or_else(|| format!("There is no page {uri}."))?;
    if uri == STEPS {
        return Ok(steps(&library.steps));
    }
    library
        .modules
        .iter()
        .find(|module| module.name == name)
        .map(|module| module.reference.clone())
        .ok_or_else(|| format!("There is no library module {name}."))
}

/// The page that lists `steps`.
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
    fn guides_and_the_library_are_read_by_their_addresses() {
        let library = Library {
            modules: vec![distill_protocol::LibraryModule {
                name: "sdf".into(),
                description: "Shapes.".into(),
                reference: "fn sphere".into(),
            }],
            steps: Vec::new(),
        };
        let modelling = read(&library, "distill://skill/modelling").unwrap();
        let ResourceContents::TextResourceContents { text, .. } = modelling else {
            panic!("not text");
        };
        assert!(text.contains("## The loop"));
        assert_eq!(
            page(&library, "distill://library/sdf").unwrap(),
            "fn sphere"
        );
        for missing in ["distill://skill/nope", "distill://library/nope", "nope"] {
            assert!(read(&library, missing).is_err(), "{missing}");
        }
        let listed = list(&library);
        assert!(
            listed
                .iter()
                .any(|page| page.uri == "distill://library/sdf")
        );
    }
}
