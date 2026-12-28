//! How long a model unit is in reality.

/// A unit that people measure lengths in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LengthUnit {
    #[default]
    Millimetres,
    Centimetres,
    Metres,
    Inches,
}

impl LengthUnit {
    /// Every unit.
    pub const ALL: [Self; 4] = [
        Self::Millimetres,
        Self::Centimetres,
        Self::Metres,
        Self::Inches,
    ];

    /// How many millimetres one of this unit is.
    pub fn millimetres(self) -> f32 {
        match self {
            Self::Millimetres => 1.0,
            Self::Centimetres => 10.0,
            Self::Metres => 1000.0,
            Self::Inches => 25.4,
        }
    }

    /// What is written after a number, such as "mm".
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Millimetres => "mm",
            Self::Centimetres => "cm",
            Self::Metres => "m",
            Self::Inches => "in",
        }
    }

    /// The unit's name, such as `millimetres`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Millimetres => "millimetres",
            Self::Centimetres => "centimetres",
            Self::Metres => "metres",
            Self::Inches => "inches",
        }
    }
}

/// How long one model unit is, in the unit that the user chose. Steps and the grid work in model
/// units, whatever this is. It counts for what leaves distill, such as an exported mesh, for sizes
/// that are shown, and for lengths that a script gives in a real unit, such as `mm(2.0)`.
///
/// It is the same in all directions. Otherwise, a distance would have no length of its own, and a
/// wall would be thicker one way than another. To stretch a model, use a step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelUnit {
    length: f32,
    unit: LengthUnit,
}

/// A model unit cannot be this long.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
#[error(
    "a model unit cannot be {0} mm long: it must be from {min} to {max}",
    min = ModelUnit::MILLIMETRES.start(),
    max = ModelUnit::MILLIMETRES.end()
)]
pub struct ModelUnitError(f32);

impl ModelUnit {
    /// The fewest and the most millimetres that a model unit may be.
    pub const MILLIMETRES: std::ops::RangeInclusive<f32> = 1e-6..=1e6;

    /// A model unit that is `length` of `unit` long, which must be within
    /// [`Self::MILLIMETRES`].
    pub fn new(length: f32, unit: LengthUnit) -> Result<Self, ModelUnitError> {
        let millimetres = length * unit.millimetres();
        if Self::MILLIMETRES.contains(&millimetres) {
            Ok(Self { length, unit })
        } else {
            Err(ModelUnitError(millimetres))
        }
    }

    /// How many of [`Self::unit`] one model unit is.
    pub fn length(self) -> f32 {
        self.length
    }

    /// The unit that the length is given in.
    pub fn unit(self) -> LengthUnit {
        self.unit
    }

    /// How many millimetres one model unit is.
    pub fn millimetres(self) -> f32 {
        self.length * self.unit.millimetres()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_is_turned_into_millimetres() {
        let inches = ModelUnit::new(2.0, LengthUnit::Inches).unwrap();
        assert_eq!(inches.millimetres(), 50.8);
        for length in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let found = ModelUnit::new(length, LengthUnit::Metres);
            assert!(found.is_err(), "{length}: {found:?}");
        }
    }
}
