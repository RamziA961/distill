//! Which unit the numbers in an exported mesh are in, and what the user has to know about it.
//! This is the only place that decides it. The Export panel says it before an export, and agents
//! and the command line are told with the files.

use distill_core::{LengthUnit, ModelUnit};
use distill_protocol::MeshFormat;

/// The numbers of an exported mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshUnits {
    format: MeshFormat,
    /// How long a model unit is, if the model has a size.
    model_unit: Option<ModelUnit>,
}

/// What the user has to know about an export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct About {
    pub text: String,
    /// Whether other programs may show the mesh at another size than the user set.
    pub is_warning: bool,
}

impl MeshUnits {
    pub fn new(format: MeshFormat, model_unit: Option<ModelUnit>) -> Self {
        Self { format, model_unit }
    }

    /// The unit that the numbers are in, or `None` for model units.
    ///
    /// Slicers take the numbers of an STL for millimetres, and a glTF is in metres by definition,
    /// even if the model has no size. An OBJ has no unit that all programs agree on, so it keeps
    /// the one that the user chose.
    pub fn unit(self) -> Option<LengthUnit> {
        match self.format {
            MeshFormat::Stl => self.model_unit.map(|_| LengthUnit::Millimetres),
            MeshFormat::Obj => self.model_unit.map(ModelUnit::unit),
            MeshFormat::Gltf => Some(LengthUnit::Metres),
        }
    }

    /// How much larger the numbers are than those of the model. If the model has no size, its
    /// numbers stay as they are.
    pub fn scale(self) -> f32 {
        match (self.model_unit, self.unit()) {
            (Some(model_unit), Some(unit)) if model_unit.unit() == unit => model_unit.length(),
            (Some(model_unit), Some(unit)) => model_unit.millimetres() / unit.millimetres(),
            _ => 1.0,
        }
    }

    /// What happens to the size of the model in this export.
    pub fn about(self) -> About {
        let (text, is_warning) = match (self.format, self.model_unit.map(ModelUnit::unit)) {
            (MeshFormat::Stl, Some(LengthUnit::Millimetres)) => (
                "The file is in millimetres, as slicers expect.".into(),
                false,
            ),
            (MeshFormat::Stl, Some(unit)) => (
                format!(
                    "The size is converted from {} to millimetres, as slicers expect.",
                    unit.name()
                ),
                false,
            ),
            (MeshFormat::Stl, None) => (
                "The model has no size. Slicers will take each model unit for a millimetre.".into(),
                true,
            ),
            // Whatever the unit is, some programs take it for another one.
            (MeshFormat::Obj, Some(unit)) => (
                format!(
                    "The file is in {}, but an OBJ cannot say so. Slicers will take the numbers \
                     for millimetres, and Blender and most game engines for metres. To keep the \
                     size, use STL for slicers and glTF for the rest.",
                    unit.name()
                ),
                true,
            ),
            (MeshFormat::Obj, None) => (
                "The model has no size. Slicers will take each model unit for a millimetre, and \
                 Blender and most game engines for a metre."
                    .into(),
                true,
            ),
            (MeshFormat::Gltf, Some(LengthUnit::Metres)) => (
                "The file is in metres, which glTF always uses.".into(),
                false,
            ),
            (MeshFormat::Gltf, Some(unit)) => (
                format!(
                    "The size is converted from {} to metres, which glTF always uses.",
                    unit.name()
                ),
                false,
            ),
            (MeshFormat::Gltf, None) => (
                "The model has no size. glTF is always in metres, so each model unit becomes a \
                 metre."
                    .into(),
                true,
            ),
        };
        About { text, is_warning }
    }
}

#[cfg(test)]
mod tests {
    use strum::IntoEnumIterator;

    use super::*;

    fn units(format: MeshFormat, unit: LengthUnit) -> MeshUnits {
        MeshUnits::new(format, Some(ModelUnit::new(2.0, unit).unwrap()))
    }

    #[test]
    fn each_format_has_the_unit_that_other_programs_expect() {
        let inches = |format| units(format, LengthUnit::Inches);
        assert!((inches(MeshFormat::Stl).scale() - 50.8).abs() < 1e-5);
        assert_eq!(inches(MeshFormat::Obj).scale(), 2.0);
        assert!((inches(MeshFormat::Gltf).scale() - 0.0508).abs() < 1e-7);
    }

    #[test]
    fn a_model_with_no_size_keeps_its_numbers_and_the_user_is_warned() {
        for format in MeshFormat::iter() {
            let units = MeshUnits::new(format, None);
            assert_eq!(units.scale(), 1.0);
            assert!(units.about().is_warning, "{format:?}");
        }
    }

    #[test]
    fn a_size_that_other_programs_would_misread_is_warned_of() {
        for format in MeshFormat::iter() {
            for unit in LengthUnit::ALL {
                let misread = format == MeshFormat::Obj;
                assert_eq!(
                    units(format, unit).about().is_warning,
                    misread,
                    "{format:?} {unit:?}"
                );
            }
        }
    }
}
