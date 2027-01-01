//! The ready-made steps. Each is a script in `assets/steps`, with a picture of what it does.
//! Once it has been added, it is a step like any other, and the object has its own copy of the
//! script.
//!
//! The comment at the start of a script describes it. The first paragraph is what it does, and
//! the second is when to use it. Models come in any units, so some values depend on the model.
//! They have a `@starts_at`, which is computed when the step is added.

use distill_script::{Places, shaders::paragraphs, start_at};

use crate::object::Extent;

/// The purpose of a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, strum::EnumIter, strum::IntoStaticStr)]
pub enum Category {
    /// Combines a shape with the model.
    Shapes,
    /// Changes the shape of the model itself.
    Change,
    /// Adds a texture to the surface of the model.
    Surface,
    /// Prepares the model for printing.
    Print,
    /// Repairs the model, or its field as a whole.
    Repair,
}

/// A ready-made step.
#[derive(Debug)]
pub struct ReadyMade {
    /// The name that clients use, with words joined by `_`.
    pub name: &'static str,
    pub category: Category,
    script: &'static str,
    /// A picture of what the step does to a model, as a PNG.
    pub picture: &'static [u8],
}

macro_rules! ready_made {
    ($category:ident, $name:literal) => {
        ReadyMade {
            name: $name,
            category: Category::$category,
            script: include_str!(concat!("../../assets/steps/", $name, ".distill.wesl")),
            picture: include_bytes!(concat!("../../assets/steps/", $name, ".png")),
        }
    };
}

/// The steps by category, with the most used first.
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

/// The step that clients call `name`.
pub fn named(name: &str) -> Option<&'static ReadyMade> {
    READY_MADE.iter().find(|step| step.name == name)
}

impl ReadyMade {
    /// The name that a step gets when it is added from this one: "drain hole".
    pub fn step_name(&self) -> String {
        self.name.replace('_', " ")
    }

    /// What the step does.
    pub fn does(&self) -> String {
        paragraphs(self.script).next().unwrap_or_default()
    }

    /// When to use the step, and what to know about it.
    pub fn when(&self) -> String {
        paragraphs(self.script).nth(1).unwrap_or_default()
    }

    /// The step's script for a model with the given `extent`. The values start as their
    /// `@starts_at` says.
    pub fn script_for(&self, extent: &Extent) -> String {
        let bounds = &extent.bounds;
        let centre = bounds.min.midpoint(bounds.max).as_dvec3().to_array();
        let places = Places {
            bottom: bounds.min.y.into(),
            // Use the top, where something that is added can be seen. While the model is empty,
            // nothing can hide it, so use the middle.
            top: match extent.is_empty {
                true => centre[1],
                false => bounds.max.y.into(),
            },
            centre,
            height: bounds.extent().y.into(),
            width: bounds.extent().x.max(bounds.extent().z).into(),
            size: bounds.extent().max_element().into(),
            model_unit: extent.model_unit,
        };
        start_at(self.script, &places).expect("the steps that come with the app are right")
    }
}

/// Converts a name from a script to the form in which it is shown: "Drain hole" for
/// `drain_hole`.
pub fn in_words(name: &str) -> String {
    let words = name.replace('_', " ");
    let mut letters = words.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

#[cfg(test)]
mod tests {
    use bevy::math::Vec3;
    use distill_core::{Aabb, LengthUnit, ModelUnit};
    use distill_script::Script;

    use super::*;

    fn filling(min: Vec3, max: Vec3) -> Extent {
        Extent {
            bounds: Aabb::new(min, max),
            is_empty: false,
            model_unit: None,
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

    /// A model that is tall and thin, so that its size in one direction says nothing about the
    /// others.
    fn pole() -> Extent {
        filling(Vec3::new(4.8, 0.0, -0.2), Vec3::new(5.2, 2000.0, 0.2))
    }

    fn plate() -> Extent {
        filling(Vec3::new(0.0, 9.8, 0.0), Vec3::new(2000.0, 10.2, 1500.0))
    }

    /// All angles are in radians. A drag changes them at the same rate, whatever the model's size.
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

    /// Each step compiles on its own and for any model, says what it does and when to use it,
    /// and has plain numbers as the default values.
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
                    // A minimum of 0 means that 0 is allowed. Any other minimum is there to
                    // prevent it.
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
            let thickness = script.parameters().iter().find(|p| p.name == "thickness");
            thickness.unwrap().default.map(|value| value as f32)
        };
        assert_eq!(thickness(cow()), Some(0.21));
        assert_eq!(thickness(bunny()), Some(0.0031));
        // One unit is 9 mm, so the wall is 2% of 93.6 mm.
        let sized = Extent {
            model_unit: ModelUnit::new(9.0, LengthUnit::Millimetres).ok(),
            ..cow()
        };
        assert_eq!(thickness(sized), Some(1.87));
    }
}
