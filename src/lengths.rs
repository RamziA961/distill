//! How lengths and sizes are written for the user.

use std::ops::RangeInclusive;

use bevy_egui::egui;
use distill_core::{LengthUnit, ModelUnit};
use distill_gpu::ValueUnit;

use crate::object::OpenObject;

/// How lengths are shown: in the unit of the model's size if it has one, and otherwise in model
/// units, without a unit.
#[derive(Clone, Copy, Debug)]
pub struct Lengths(Option<ModelUnit>);

impl Lengths {
    /// Whether the model has a size. If not, lengths are shown in model units.
    pub fn has_unit(self) -> bool {
        self.0.is_some()
    }

    pub fn of(object: Option<&OpenObject>) -> Self {
        Self(object.and_then(OpenObject::model_unit))
    }

    /// How many of the unit that is shown one model unit is.
    fn factor(self) -> f32 {
        self.0.map_or(1.0, ModelUnit::length)
    }

    /// `length`, which is in model units, in the unit that is shown.
    pub fn shown(self, length: f32) -> f32 {
        length * self.factor()
    }

    /// `shown`, which is in the unit that is shown, in model units.
    pub fn in_model_units(self, shown: f32) -> f32 {
        shown / self.factor()
    }

    /// The unit after a number, with a space before it, or nothing for model units.
    pub fn suffix(self) -> String {
        self.0.map_or_else(String::new, |model_unit| {
            format!(" {}", model_unit.unit().symbol())
        })
    }

    /// The unit in a sentence.
    pub fn unit(self) -> &'static str {
        self.0
            .map_or("model units", |model_unit| model_unit.unit().name())
    }

    /// The `sides` of a box, which are in model units, as they are shown: "80 × 25.4 × 3.2 mm".
    /// The longest has four significant figures, and the others have no more decimals than it.
    pub fn sides(self, sides: &[f32]) -> String {
        let sides: Vec<f32> = sides.iter().map(|side| self.shown(*side)).collect();
        let places = decimals(sides.iter().copied().fold(0.0, f32::max));
        let sides = sides.iter().map(|side| {
            let side = format!("{side:.places$}");
            match side.contains('.') {
                true => side.trim_end_matches('0').trim_end_matches('.').to_string(),
                false => side,
            }
        });
        sides.collect::<Vec<_>>().join(" × ") + &self.suffix()
    }

    /// `length`, which is in model units, as it is shown.
    pub fn text(self, length: f32) -> String {
        format!("{}{}", number(self.shown(length)), self.suffix())
    }

    /// `volume`, which is in cubed model units, as it is shown.
    pub fn volume(self, volume: f32) -> String {
        let volume = volume * self.factor().powi(3);
        // A small part has very few cubic metres.
        let decimals = decimals_up_to(12, volume);
        let volume = format!("{volume:.decimals$}");
        match self.has_unit() {
            true => format!("{volume}{}³", self.suffix()),
            false => volume,
        }
    }
}

/// The unit that a client calls `unit`.
pub fn from_client(unit: distill_protocol::LengthUnit) -> LengthUnit {
    match unit {
        distill_protocol::LengthUnit::Millimetres => LengthUnit::Millimetres,
        distill_protocol::LengthUnit::Centimetres => LengthUnit::Centimetres,
        distill_protocol::LengthUnit::Metres => LengthUnit::Metres,
        distill_protocol::LengthUnit::Inches => LengthUnit::Inches,
    }
}

/// What clients call `unit`.
pub fn for_client(unit: LengthUnit) -> distill_protocol::LengthUnit {
    match unit {
        LengthUnit::Millimetres => distill_protocol::LengthUnit::Millimetres,
        LengthUnit::Centimetres => distill_protocol::LengthUnit::Centimetres,
        LengthUnit::Metres => distill_protocol::LengthUnit::Metres,
        LengthUnit::Inches => distill_protocol::LengthUnit::Inches,
    }
}

/// The unit of a value that a client calls `unit`.
pub fn value_unit_from_client(unit: distill_protocol::ValueUnit) -> ValueUnit {
    match unit {
        distill_protocol::ValueUnit::Model => ValueUnit::MODEL,
        distill_protocol::ValueUnit::Real(unit) => ValueUnit(Some(from_client(unit))),
    }
}

/// What clients call `unit`, the unit of a value.
pub fn value_unit_for_client(ValueUnit(unit): ValueUnit) -> distill_protocol::ValueUnit {
    match unit {
        None => distill_protocol::ValueUnit::Model,
        Some(unit) => distill_protocol::ValueUnit::Real(for_client(unit)),
    }
}

/// `value` with four significant figures, without an exponent.
pub fn number(value: f32) -> String {
    if value == 0.0 || !value.is_finite() {
        return format!("{value}");
    }
    let decimals = decimals(value);
    format!("{value:.decimals$}")
}

/// The number of decimals that gives `value` four significant figures, from none to six.
fn decimals(value: f32) -> usize {
    decimals_up_to(6, value)
}

fn decimals_up_to(most: i32, value: f32) -> usize {
    if value == 0.0 || !value.is_finite() {
        return 0;
    }
    (3 - value.abs().log10().floor() as i32).clamp(0, most) as usize
}

/// `value` with this many significant figures.
pub fn rounded(value: f64, figures: usize) -> f64 {
    let text = format!("{value:.*e}", figures.saturating_sub(1));
    text.parse().unwrap_or(value)
}

/// A field for a length, which can be typed, or dragged by a hundredth of itself per pixel.
/// Returns the new length if the user changed it.
///
/// The field shows all of `value`, so clicking into it and leaving it changes nothing. egui drops
/// the text that is being typed if the value is not the same in the next frame. A caller that
/// stores the length in another form, such as in model units, therefore has to pass it through
/// [`rounded`], which removes the error of converting it back.
pub fn field(
    ui: &mut egui::Ui,
    value: f64,
    range: RangeInclusive<f64>,
    suffix: &str,
) -> (egui::Response, Option<f64>) {
    let mut edited = value;
    let written = value.to_string();
    let written = written.split_once('.').map_or(0, |(_, after)| after.len());
    let response = ui.add(
        egui::DragValue::new(&mut edited)
            .speed(value.abs() * 0.01)
            .range(range)
            .clamp_existing_to_range(false)
            .max_decimals(written.max(decimals(value as f32)))
            .suffix(suffix),
    );
    (response, (edited != value).then_some(edited))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sides_are_short_and_in_the_unit_of_the_model() {
        assert_eq!(Lengths(None).sides(&[2.0, 0.5, 100.0]), "2 × 0.5 × 100");
        let inches = ModelUnit::new(2.0, LengthUnit::Inches).unwrap();
        let sides = Lengths(Some(inches)).sides(&[1.5, 0.123_45, 0.05]);
        assert_eq!(sides, "3 × 0.247 × 0.1 in");
        assert_eq!(Lengths(Some(inches)).volume(1.0), "8.000 in³");
        assert_eq!(Lengths(None).volume(1.0), "1.000");
        let metres = ModelUnit::new(0.005, LengthUnit::Metres).unwrap();
        assert_eq!(Lengths(Some(metres)).volume(1.0), "0.0000001250 m³");
    }

    /// Otherwise, the text that is being typed would be lost.
    #[test]
    fn a_typed_length_is_the_same_after_it_was_stored_in_model_units() {
        let inches = Lengths(Some(ModelUnit::new(0.373, LengthUnit::Inches).unwrap()));
        for typed in 1..2000 {
            let typed = f64::from(typed) / 100.0;
            let stored = inches.in_model_units(typed as f32);
            assert_eq!(rounded(f64::from(inches.shown(stored)), 6), typed);
        }
    }

    #[test]
    fn numbers_keep_four_significant_figures() {
        assert_eq!(number(12.3456), "12.35");
        assert_eq!(number(0.123456), "0.1235");
        assert_eq!(number(-3.0), "-3.000");
        assert_eq!(number(1234.5), "1234");
        assert_eq!(number(0.0), "0");
    }
}
