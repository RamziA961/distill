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
    /// The content of its object file.
    pub file: &'static [u8],
    /// A picture of it, as a PNG.
    pub picture: &'static [u8],
}

macro_rules! example {
    ($name:literal, $title:literal, $about:literal) => {
        Example {
            name: $name,
            title: $title,
            about: $about,
            file: include_bytes!(concat!("../../assets/examples/", $name, ".distill")),
            picture: include_bytes!(concat!("../../assets/examples/", $name, ".png")),
        }
    };
}

/// The examples, with the easiest to follow first.
pub const EXAMPLES: [Example; 3] = [
    example!(
        "phone_stand",
        "Phone stand",
        "Shapes that are joined and cut. Move the lip to fit your phone."
    ),
    example!(
        "pot",
        "Pot",
        "A tiled surface, and a wall that stays 3 mm thick when you change the size."
    ),
    example!(
        "lantern",
        "Lantern",
        "An open web around a candle. Three of its steps are scripts to read and change."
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
    use distill_gpu::Script;

    use super::*;

    /// The scripts call the library, so a change to it could break an example.
    #[test]
    fn every_example_can_be_read_has_a_size_and_compiles() {
        for example in &EXAMPLES {
            let name = example.name;
            let object = ObjectFile::read(example.file).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(object.model_unit.is_some(), "{name} has no size");
            for step in &object.steps {
                let title = step.name.as_deref().expect("every step has a name");
                if let KindFile::Script(script) = &step.kind {
                    Script::compile(&script.text)
                        .unwrap_or_else(|e| panic!("{name}, {title}: {e}"));
                }
            }
        }
    }
}
