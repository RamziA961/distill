//! The steps that come ready made: each a script in `assets/steps`, with a picture of what
//! it does. Once added, one is a step like any other, with its script the object's own.
//!
//! A script tells of itself in its comments. Its first paragraph is what it does, its second
//! when to use it, and what is above an `override` is what that value is. A line
//! `// Starts at: bottom + 2% of height` there says what the value starts at, worked out from
//! the model as the step is added, as models come in any units.

use distill_core::Aabb;
use distill_gpu::shaders::paragraphs;

/// What starts the line saying what the value under it starts at.
const STARTS_AT: &str = "// Starts at: ";

/// A step that comes ready made.
#[derive(Debug)]
pub struct ReadyMade {
    /// What clients name it as, in words joined by `_`.
    pub name: &'static str,
    script: &'static str,
    /// What it does to a model, as a PNG.
    pub picture: &'static [u8],
}

macro_rules! ready_made {
    ($name:literal) => {
        ReadyMade {
            name: $name,
            script: include_str!(concat!("../assets/steps/", $name, ".distill.wesl")),
            picture: include_bytes!(concat!("../assets/steps/", $name, ".png")),
        }
    };
}

/// The steps, those used most first.
pub const READY_MADE: [ReadyMade; 5] = [
    ready_made!("hollow"),
    ready_made!("drain_hole"),
    ready_made!("flat_base"),
    ready_made!("cut"),
    ready_made!("twist"),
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

    /// Its script for a model that fills `bounds`: each value that says what it starts at
    /// has that as its default, in place of saying so.
    pub fn script_for(&self, bounds: &Aabb) -> String {
        let mut script = String::new();
        let mut starts_at = None;
        for line in self.script.lines() {
            if let Some(start) = line.strip_prefix(STARTS_AT) {
                starts_at = Some(start);
                continue;
            }
            match starts_at.take() {
                None => script.push_str(line),
                Some(start) => {
                    let (declared, _) = line.split_once('=').expect("a value has a default");
                    let value = value_at(start, bounds).expect("what it starts at can be read");
                    script.push_str(&format!("{declared}= {value:?};"));
                }
            }
            script.push('\n');
        }
        script
    }
}

/// What `start`, such as `bottom + 2% of height`, comes to for a model that fills `bounds`,
/// rounded to about a thousandth of its size. `None` if it cannot be read.
fn value_at(start: &str, bounds: &Aabb) -> Option<f64> {
    let terms: Option<Vec<f32>> = start
        .split(" + ")
        .map(|term| term_at(term, bounds))
        .collect();
    let value = f64::from(terms?.iter().sum::<f32>());
    let size = f64::from(bounds.extent().max_element());
    let decimals = (3.0 - size.log10().floor()).clamp(0.0, 12.0) as usize;
    let rounded: f64 = format!("{value:.decimals$}").parse().ok()?;
    // Not -0.
    Some(rounded + 0.0)
}

/// A place on the model, or a share of its size.
fn term_at(term: &str, bounds: &Aabb) -> Option<f32> {
    let centre = (bounds.min + bounds.max) / 2.0;
    if let Some((share, of)) = term.split_once("% of ") {
        let whole = match of {
            "size" => bounds.extent().max_element(),
            "height" => bounds.extent().y,
            _ => return None,
        };
        return Some(share.parse::<f32>().ok()? / 100.0 * whole);
    }
    Some(match term {
        "bottom" => bounds.min.y,
        "centre x" => centre.x,
        "centre y" => centre.y,
        "centre z" => centre.z,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use bevy::math::Vec3;
    use distill_gpu::Script;

    use super::*;

    fn cow() -> Aabb {
        Aabb::new(Vec3::new(-4.0, -3.637, -1.7), Vec3::new(6.4, 2.763, 1.7))
    }

    fn bunny() -> Aabb {
        Aabb::new(
            Vec3::new(-0.095, 0.033, -0.062),
            Vec3::new(0.061, 0.187, 0.059),
        )
    }

    #[test]
    fn a_value_starts_at_a_tidy_number_for_the_models_size() {
        for (start, on_cow, on_bunny) in [
            ("2% of size", 0.21, 0.0031),
            ("bottom", -3.64, 0.033),
            ("centre x", 1.2, -0.017),
            ("centre z", 0.0, -0.0015),
            ("bottom + 2% of height", -3.51, 0.0361),
        ] {
            assert_eq!(value_at(start, &cow()), Some(on_cow), "{start}");
            assert_eq!(value_at(start, &bunny()), Some(on_bunny), "{start}");
        }
        assert_eq!(value_at("2% of nothing", &cow()), None);
        assert_eq!(value_at("somewhere", &cow()), None);
    }

    /// Each compiles for any model, says what it does and when to use it, and what its
    /// values start at shows as their defaults and not as a comment that does nothing.
    #[test]
    fn every_step_tells_of_itself_and_compiles() {
        for step in &READY_MADE {
            assert!(!step.does().is_empty(), "{}", step.name);
            assert!(!step.when().is_empty(), "{}", step.name);
            for bounds in [cow(), bunny()] {
                let script = step.script_for(&bounds);
                assert!(!script.contains("Starts at"), "{script}");
                let compiled = Script::compile(&script)
                    .unwrap_or_else(|error| panic!("{}: {error}", step.name));
                for parameter in compiled.parameters() {
                    assert!(parameter.default.is_some(), "{}: {parameter:?}", step.name);
                }
            }
        }
        let thickness = |bounds| {
            let script = Script::compile(&READY_MADE[0].script_for(&bounds)).unwrap();
            script.parameters()[0].default.map(|value| value as f32)
        };
        assert_eq!(thickness(cow()), Some(0.21));
        assert_eq!(thickness(bunny()), Some(0.0031));
    }
}
