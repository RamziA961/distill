//! The units that a parameter's value can be in. A script says with `@unit(mm)` that a value is a
//! length in millimetres. It is converted before the script gets it, so scripts always work in
//! model units.

use distill_core::{LengthUnit, ModelUnit};

/// The unit of a parameter's value: a real one such as millimetres, or model units if this is
/// `None`.
///
/// A length in millimetres stays the same when the model's size is changed. A length in model units
/// grows and shrinks with the model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ValueUnit(pub Option<LengthUnit>);

/// How many millimetres a model unit counts as in scripts, if the model has no size.
const NO_SIZE: f32 = 1.0;

/// How many millimetres a model unit is. Scripts take it for one millimetre if the model has no
/// size.
pub(crate) fn millimetres(model_unit: Option<ModelUnit>) -> f32 {
    model_unit.map_or(NO_SIZE, ModelUnit::millimetres)
}

impl ValueUnit {
    /// Model units, which are the units of the mesh.
    pub const MODEL: Self = Self(None);

    /// Every unit, for a list that the user can choose from.
    pub fn all() -> impl Iterator<Item = Self> {
        std::iter::once(Self::MODEL).chain(LengthUnit::ALL.map(|unit| Self(Some(unit))))
    }

    /// What scripts call the unit: `model`, `mm`, `cm`, `m` or `in`.
    pub fn name(self) -> &'static str {
        self.0.map_or("model", LengthUnit::symbol)
    }

    /// The unit that scripts call `name`.
    pub(crate) fn named(name: &str) -> Option<Self> {
        Self::all().find(|unit| unit.name() == name)
    }

    /// Converts `value` from this unit to `other`, on a model whose units are `model_unit` long.
    /// Six significant figures are kept, which removes the error of converting it.
    pub(crate) fn convert(self, value: f64, other: Self, model_unit: Option<ModelUnit>) -> f64 {
        let factor = self.in_other(other, model_unit);
        if factor == 1.0 {
            return value;
        }
        let value = value * factor;
        format!("{value:.5e}").parse().unwrap_or(value)
    }

    /// How many of `other` one of this unit is, on a model whose units are `model_unit` long.
    pub fn in_other(self, other: Self, model_unit: Option<ModelUnit>) -> f64 {
        if self == other {
            return 1.0;
        }
        let long = |unit: Self| match unit.0 {
            Some(unit) => f64::from(unit.millimetres()),
            None => f64::from(millimetres(model_unit)),
        };
        long(self) / long(other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_is_converted_through_the_model_unit() {
        let inches = ValueUnit(Some(LengthUnit::Inches));
        let unit = ModelUnit::new(5.08, LengthUnit::Centimetres).ok();
        assert!((ValueUnit::MODEL.in_other(inches, unit) - 2.0).abs() < 1e-6);
        assert!((inches.in_other(ValueUnit::MODEL, None) - 25.4).abs() < 1e-6);
    }
}
