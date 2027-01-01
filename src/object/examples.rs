//! The example objects, which come with the app. Each is an object file in `assets/examples`
//! that was made in the app, with a picture of it. Opening one gives the user a copy that has
//! not been saved anywhere, so the example itself stays as it is.

/// An example object.
#[derive(Debug)]
pub struct Example {
    /// The name that the object has when it is opened.
    pub name: &'static str,
    pub title: &'static str,
    /// What there is to learn from it.
    pub about: &'static str,
    pub category: Category,
    /// The content of its object file.
    pub file: &'static [u8],
    /// A picture of it, as a PNG.
    pub picture: &'static [u8],
}

/// The category that an example belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Printing,
    Engineering,
}

impl Category {
    /// The name that the card shows.
    pub fn label(self) -> &'static str {
        match self {
            Self::Printing => "Printing",
            Self::Engineering => "Engineering",
        }
    }
}

macro_rules! example {
    ($name:literal, $title:literal, $about:literal, $category:expr) => {
        Example {
            name: $name,
            title: $title,
            about: $about,
            category: $category,
            file: include_bytes!(concat!("../../assets/examples/", $name, ".distill")),
            picture: include_bytes!(concat!("../../assets/examples/", $name, ".png")),
        }
    };
}

/// The examples, with the easiest to follow first.
pub const EXAMPLES: [Example; 5] = [
    example!(
        "phone_stand",
        "Phone stand",
        "Shapes that are joined and cut. Move the lip to fit your phone.",
        Category::Printing
    ),
    example!(
        "pot",
        "Pot",
        "A tiled surface, and a wall that stays 3 mm thick when you change the size.",
        Category::Printing
    ),
    example!(
        "lantern",
        "Lantern",
        "An open web around a candle, with scripts to read and change.",
        Category::Printing
    ),
    example!(
        "shaft_support",
        "Shaft support",
        "A bearing support with ribs and bolt slots. Make the plate thicker or the shaft higher in its module, and every part follows.",
        Category::Engineering
    ),
    example!(
        "planetary_gears",
        "Planetary gears",
        "A ring, a sun and four planets, and a flange with bolt holes. A module has the shape of the teeth, which all the gears share.",
        Category::Engineering
    ),
];

// Object files are in Git LFS. Without it, a checkout has a few lines of text in their place, and
// the app would be built with examples that cannot be opened. Only builds for users are checked, so
// that linting does not need the files.
#[cfg(not(debug_assertions))]
const _: () = {
    let mut i = 0;
    while i < EXAMPLES.len() {
        let is_zip = matches!(EXAMPLES[i].file, [b'P', b'K', ..]);
        assert!(
            is_zip,
            "an example is not an object file: run `git lfs pull`"
        );
        i += 1;
    }
};

#[cfg(test)]
mod tests {
    use distill_core::object::{KindFile, ObjectFile};
    use distill_script::{Modules, Script};

    use super::*;

    /// The scripts call the library, so a change to it could break an example.
    #[test]
    fn every_example_can_be_read_has_a_size_and_compiles() {
        for example in &EXAMPLES {
            let name = example.name;
            let object = ObjectFile::read(example.file).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(object.model_unit.is_some(), "{name} has no size");
            let modules = Modules::compile(&object.pipeline.modules);
            for step in &object.pipeline.steps {
                let title = step.name.as_deref().expect("every step has a name");
                if let KindFile::Script(script) = &step.kind {
                    Script::compile_with(&script.text, &modules)
                        .unwrap_or_else(|e| panic!("{name}, {title}: {e}"));
                }
            }
        }
    }
}
