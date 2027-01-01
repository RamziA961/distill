//! The modelling guides, built into this server from `skill/`. They teach the judgement that no
//! tool or library reference gives. One guide is read before any modelling. It lists the others
//! and says when to read each, so an agent reads only what its task needs.

/// The start of every guide's address.
pub const PREFIX: &str = "distill://skill/";

/// One of the guides.
pub struct Guide {
    /// The part of its address after [`PREFIX`]. This is also the name of its file in `skill/`,
    /// without `.md`.
    pub name: &'static str,
    pub title: &'static str,
    /// When to read the guide, or what it contains. An agent chooses guides by this alone.
    pub description: &'static str,
    text: &'static str,
}

/// Makes the guide `$name` from its file.
macro_rules! guide {
    ($name:literal, $title:literal, $description:literal $(,)?) => {
        Guide {
            name: $name,
            title: $title,
            description: $description,
            text: include_str!(concat!("../skill/", $name, ".md")),
        }
    };
}

/// The address of the guide to read first.
pub const FIRST_PAGE: &str = "distill://skill/modelling";

/// The guide to read first.
const FIRST: Guide = guide!(
    "modelling",
    "Modelling with distill",
    "Read before modelling: the coordinates, the working loop, looking at the result, the order \
     of steps and choosing sizes, with a list of the other guides and when to read each.",
);

/// The guides to read when a task needs them, in the order in which they are listed.
const OTHERS: [Guide; 12] = [
    guide!(
        "modelling/from-nothing",
        "Starting from nothing",
        "Making an object with no mesh: laying it out, sizing its box, placing parts by each \
         other, and checking that they join and look right.",
    ),
    guide!(
        "modelling/changing-a-mesh",
        "Changing a mesh",
        "Working on an imported mesh: finding where its features are, and the two ways to \
         change it.",
    ),
    guide!(
        "modelling/measuring",
        "Measuring",
        "Finding where something is, how thick a wall is, whether a hole goes through, or whether \
         a model is in one piece: what the shape, extents, rays, points and volume tell.",
    ),
    guide!(
        "modelling/distances",
        "Distances and the grid",
        "Before hollowing or offsetting after any other step, or when `status` shows a high \
         `steepness`, `cut` or `coarsened`: which steps keep distances true, and how the grid \
         follows them.",
    ),
    guide!(
        "modelling/modules",
        "Sharing sizes and functions between steps",
        "Before writing scripts for several steps that depend on the same sizes or formulas, such \
         as the parts of one wheel: how to keep those in one place.",
    ),
    guide!(
        "modelling/printing",
        "Modelling for a 3D printer",
        "Only when the user has said that it is to be printed: how it stands, parts that fit \
         together, holes that empty a hollow, and which lattice suits which kind of printer.",
    ),
    guide!(
        "modelling/machining",
        "Modelling for machining",
        "Only when the user has said that it is to be milled, drilled or turned, such as on a CNC \
         machine: what a cutter can reach, round inside corners, holes, and what a machine shop \
         needs besides the mesh.",
    ),
    guide!(
        "modelling/troubleshooting",
        "When something looks wrong",
        "An error or a warning in an answer, or a result that vanished, has holes, is uneven or is cut \
         off: the usual causes.",
    ),
    guide!(
        "recipes/containers",
        "Recipes: containers",
        "A box or other closed hollow with an opening; a lattice inside, to make a model light but \
         stiff; an open web of its surface; a vase, bowl or cup.",
    ),
    guide!(
        "recipes/reshaping",
        "Recipes: reshaping a model",
        "Making a model symmetric, twisting, bending, smoothing, thickening or thinning it, or \
         roughening or texturing its surface.",
    ),
    guide!(
        "recipes/attachments",
        "Recipes: adding to a model",
        "A plinth, a pattern of holes or studs, a hanging loop or a handle.",
    ),
    guide!(
        "recipes/products",
        "Recipes: objects from shapes alone",
        "A product made from nothing: a body, with seams, guards, handles or wheels fixed to it.",
    ),
];

/// Every guide, starting with the one to read first.
pub fn all() -> impl Iterator<Item = &'static Guide> {
    std::iter::once(&FIRST).chain(&OTHERS)
}

/// The text of the guide `name`, if it exists. The first guide's text ends with a list of the
/// others.
pub fn read(name: &str) -> Option<String> {
    let guide = all().find(|guide| guide.name == name)?;
    let mut text = guide.text.to_string();
    if guide.name == FIRST.name {
        text.push_str("\n## Read when the task calls for it\n\n");
        for other in &OTHERS {
            text.push_str(&format!(
                "- `{PREFIX}{}`: {}\n",
                other.name, other.description
            ));
        }
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    /// The guides link to each other by address, and every such address must be served.
    #[test]
    fn the_guides_link_only_to_guides_that_exist() {
        for guide in all() {
            assert!(guide.text.starts_with("# "), "{} has no title", guide.name);
            for name in guide
                .text
                .split('`')
                .filter_map(|part| part.strip_prefix(PREFIX))
            {
                assert!(read(name).is_some(), "{} links to {name}", guide.name);
            }
        }
    }

    #[test]
    fn the_first_guide_lists_every_other() {
        assert_eq!(FIRST_PAGE, format!("{PREFIX}{}", FIRST.name));
        let first = read(FIRST.name).unwrap();
        for other in &OTHERS {
            assert!(first.contains(&format!("`{PREFIX}{}`", other.name)));
        }
        assert!(read("nope").is_none());
    }

    /// A guide that is written but not served would never be read.
    #[test]
    fn every_file_is_served() {
        let skill = Path::new(env!("CARGO_MANIFEST_DIR")).join("skill");
        let pages = |folder: &str| -> Vec<PathBuf> {
            let entries = std::fs::read_dir(skill.join(folder)).unwrap();
            entries.map(|entry| entry.unwrap().path()).collect()
        };
        for page in ["", "modelling", "recipes"].into_iter().flat_map(pages) {
            if page.extension().is_none_or(|extension| extension != "md") {
                continue;
            }
            let file = page.strip_prefix(&skill).unwrap();
            assert!(
                all().any(|guide| Path::new(guide.name).with_extension("md") == file),
                "{} is not served",
                file.display()
            );
        }
    }
}
