//! The steps that come ready made: each a script in `assets/steps`, with a picture of what
//! it does. Once added, one is a step like any other, with its script the object's own.
//!
//! A script's opening comment tells of it: its first paragraph is what it does, its second
//! when to use it. A value that depends on the model, as models come in any units, has a
//! `@starts_at`, worked out as the step is added.

use distill_gpu::{Places, shaders::paragraphs, start_at};

use crate::object::Extent;

/// What a step to add is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, strum::EnumIter, strum::IntoStaticStr)]
pub enum Category {
    /// Puts a shape together with the model.
    Shapes,
    /// Changes the model's own shape.
    Change,
    /// Textures the model's surface.
    Surface,
    /// Gets the model ready to print.
    Print,
    /// Mends the model or its field as a whole.
    Repair,
}

/// A step that comes ready made.
#[derive(Debug)]
pub struct ReadyMade {
    /// What clients name it as, in words joined by `_`.
    pub name: &'static str,
    pub category: Category,
    script: &'static str,
    /// What it does to a model, as a PNG.
    pub picture: &'static [u8],
}

macro_rules! ready_made {
    ($category:ident, $name:literal) => {
        ReadyMade {
            name: $name,
            category: Category::$category,
            script: include_str!(concat!("../assets/steps/", $name, ".distill.wesl")),
            picture: include_bytes!(concat!("../assets/steps/", $name, ".png")),
        }
    };
}

/// The steps, by category, and those used most first.
pub const READY_MADE: [ReadyMade; 28] = [
    ready_made!(Shapes, "ball"),
    ready_made!(Shapes, "box"),
    ready_made!(Shapes, "cylinder"),
    ready_made!(Shapes, "cone"),
    ready_made!(Shapes, "capsule"),
    ready_made!(Shapes, "torus"),
    ready_made!(Shapes, "tube"),
    ready_made!(Shapes, "prism"),
    ready_made!(Shapes, "wedge"),
    ready_made!(Change, "cut"),
    ready_made!(Change, "mirror"),
    ready_made!(Change, "offset"),
    ready_made!(Change, "smooth"),
    ready_made!(Change, "bend"),
    ready_made!(Change, "twist"),
    ready_made!(Surface, "knurl"),
    ready_made!(Surface, "hexagons"),
    ready_made!(Surface, "scales"),
    ready_made!(Surface, "weave"),
    ready_made!(Surface, "leather"),
    ready_made!(Surface, "wood"),
    ready_made!(Surface, "ripples"),
    ready_made!(Surface, "noise"),
    ready_made!(Print, "hollow"),
    ready_made!(Print, "lattice"),
    ready_made!(Print, "voronoi_web"),
    ready_made!(Print, "drain_hole"),
    ready_made!(Print, "flat_base"),
];

/// The step clients name as `name`.
pub fn named(name: &str) -> Option<&'static ReadyMade> {
    READY_MADE.iter().find(|step| step.name == name)
}

impl ReadyMade {
    /// What a step added from it is called: "drain hole".
    pub fn step_name(&self) -> String {
        self.name.replace('_', " ")
    }

    /// What it does.
    pub fn does(&self) -> String {
        paragraphs(self.script).next().unwrap_or_default()
    }

    /// When to use it, and what to know of it.
    pub fn when(&self) -> String {
        paragraphs(self.script).nth(1).unwrap_or_default()
    }

    /// Its script for a model that reaches as far as `extent`, its values starting at what
    /// they say they do.
    pub fn script_for(&self, extent: &Extent) -> String {
        let bounds = &extent.bounds;
        let centre = bounds.min.midpoint(bounds.max).as_dvec3().to_array();
        let places = Places {
            bottom: bounds.min.y.into(),
            // Where something added shows, or the middle while there is nothing to hide it.
            top: match extent.is_empty {
                true => centre[1],
                false => bounds.max.y.into(),
            },
            centre,
            height: bounds.extent().y.into(),
            width: bounds.extent().x.max(bounds.extent().z).into(),
            size: bounds.extent().max_element().into(),
        };
        start_at(self.script, &places).expect("the steps that come with the app are right")
    }
}

/// A name in a script as it is shown: "Drain hole" for `drain_hole`.
pub fn in_words(name: &str) -> String {
    let words = name.replace('_', " ");
    let mut letters = words.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

#[cfg(test)]
mod tests {
    use bevy::math::Vec3;
    use distill_core::Aabb;
    use distill_gpu::Script;

    use super::*;

    fn filling(min: Vec3, max: Vec3) -> Extent {
        Extent {
            bounds: Aabb::new(min, max),
            is_empty: false,
        }
    }

    fn cow() -> Extent {
        filling(Vec3::new(-4.0, -3.637, -1.7), Vec3::new(6.4, 2.763, 1.7))
    }

    fn bunny() -> Extent {
        filling(
            Vec3::new(-0.095, 0.033, -0.062),
            Vec3::new(0.061, 0.187, 0.059),
        )
    }

    /// Tall and thin, so a measure along it says nothing of one across.
    fn pole() -> Extent {
        filling(Vec3::new(4.8, 0.0, -0.2), Vec3::new(5.2, 2000.0, 0.2))
    }

    fn plate() -> Extent {
        filling(Vec3::new(0.0, 9.8, 0.0), Vec3::new(2000.0, 10.2, 1500.0))
    }

    /// Every turn is in radians, and goes by the same part of one whatever the model's size.
    #[test]
    fn turns_go_by_five_degrees() {
        for step in &READY_MADE {
            let script = Script::compile(&step.script_for(&bunny())).unwrap();
            for turn in script.parameters().iter().filter(|p| p.name == "turn") {
                assert!(turn.about.as_ref().unwrap().contains("in radians"));
                let nudge = turn.limits.nudge.unwrap();
                assert!((nudge.to_degrees() - 5.0).abs() < 1e-3, "{}", step.name);
            }
        }
    }

    /// Each compiles as it is and for any model, says what it does and when to use it, and
    /// has plain numbers as its values' defaults.
    #[test]
    fn every_step_tells_of_itself_and_compiles() {
        for step in &READY_MADE {
            assert!(!step.does().is_empty(), "{}", step.name);
            assert!(!step.when().is_empty(), "{}", step.name);
            Script::compile(step.script).unwrap_or_else(|error| panic!("{}: {error}", step.name));
            for extent in [cow(), bunny(), pole(), plate()] {
                let script = step.script_for(&extent);
                assert!(!script.contains("@starts_at"), "{script}");
                let compiled = Script::compile(&script)
                    .unwrap_or_else(|error| panic!("{}: {error}", step.name));
                for parameter in compiled.parameters() {
                    let start = parameter.default;
                    let is_within = start.is_some_and(|start| parameter.limits.contain(start));
                    assert!(is_within, "{}: {parameter:?}", step.name);
                    // A least of 0 says so. Any other is there to keep it from that.
                    let name = &parameter.name;
                    let said = Script::compile(step.script).unwrap();
                    let said = said.parameters().iter().find(|p| p.name == *name).unwrap();
                    if said.limits.min.is_none() {
                        assert_ne!(parameter.limits.min, Some(0.0), "{}: {name}", step.name);
                    }
                }
            }
        }
        let top = |extent: Extent| {
            let script = Script::compile(&named("ball").unwrap().script_for(&extent)).unwrap();
            let y = script.parameters().iter().find(|p| p.name == "y").unwrap();
            y.default.map(|value| value as f32)
        };
        assert_eq!(top(cow()), Some(2.76));
        let empty = Extent {
            is_empty: true,
            ..cow()
        };
        assert_eq!(top(empty), Some(-0.44));
        let thickness = |bounds| {
            let script = Script::compile(&named("hollow").unwrap().script_for(&bounds)).unwrap();
            script.parameters()[0].default.map(|value| value as f32)
        };
        assert_eq!(thickness(cow()), Some(0.21));
        assert_eq!(thickness(bunny()), Some(0.0031));
    }
}
