//! How an object is written in `object.ron`. Only this module and the formats in it know that
//! there are versions. The rest of the app reads and writes an [`ObjectFile`].
//!
//! Each format is a module with everything that a file in it contains, as plain data without any
//! checks. It describes files that exist, so it must not change.
//! A breaking change needs a new format. The docs of `distill_format` say which changes are.

use std::{collections::BTreeMap, io, sync::Arc};

use distill_format::{Contents, Format};
use serde::{Deserialize, de::DeserializeOwned};

use super::{
    BuiltIn, KindFile, MESH, ObjectFile, ObjectFileError, Operation, PipelineFile, ScriptFile,
    SourceFile, StepFile,
};
use crate::{LengthUnit, ModelUnit, ModelUnitError, TriangleMesh, WorkBox};

#[cfg(test)]
mod tests;
mod v1;

distill_format::formats! {
    type Newest;
    1 => v1::Object,
}

/// The text of an `object.ron`.
struct Ron<'a>(&'a str);

impl Contents for Ron<'_> {
    type Error = ObjectFileError;

    fn number(&self) -> Result<u32, ObjectFileError> {
        #[derive(Deserialize)]
        struct Number {
            format: u32,
        }
        self.parse().map(|Number { format }| format)
    }

    fn parse<T: DeserializeOwned>(&self) -> Result<T, ObjectFileError> {
        Ok(ron::from_str(self.0)?)
    }
}

/// Makes an object from `text`, whichever version of distill wrote it. If the object has a mesh,
/// `file` is called with the name of its `.glb` and returns that file's contents.
pub fn read(
    text: &str,
    file: impl FnOnce(&str) -> Result<Vec<u8>, ObjectFileError>,
) -> Result<ObjectFile, ObjectFileError> {
    let Newest {
        source,
        model_unit,
        modules,
        steps,
        ..
    } = distill_format::read(&Ron(text))?;
    let steps = steps.into_iter().zip(1..).map(|(step, number)| {
        StepFile::try_from(step).map_err(|why| ObjectFileError::Step(number, why))
    });
    let steps = steps.collect::<Result<_, _>>()?;
    let source = match source {
        v1::Source::Mesh(name) => {
            let alone = |_: &str| Err(io::Error::other("a mesh in an object is one file"));
            let mesh = TriangleMesh::read_gltf(&file(&name)?, alone)?;
            SourceFile::Mesh(Arc::new(mesh))
        }
        v1::Source::Blank { size } => SourceFile::Blank(WorkBox::new(size)?),
    };
    let model_unit = model_unit.map(ModelUnit::try_from).transpose()?;
    Ok(ObjectFile {
        pipeline: PipelineFile { steps, modules },
        source,
        model_unit,
    })
}

/// The whole object as text, except its mesh, which the text only names.
pub fn write(object: &ObjectFile) -> String {
    let text = Newest {
        format: Newest::NUMBER,
        source: match &object.source {
            SourceFile::Mesh(_) => v1::Source::Mesh(MESH.into()),
            SourceFile::Blank(work_box) => v1::Source::Blank {
                size: work_box.side(),
            },
        },
        model_unit: object.model_unit.map(v1::ModelUnit::from),
        modules: object.pipeline.modules.clone(),
        steps: object.pipeline.steps.iter().map(v1::Step::from).collect(),
    };
    let config = ron::ser::PrettyConfig::new().escape_strings(false);
    // This is plain data, which RON can always write.
    ron::ser::to_string_pretty(&text, config).expect("objects serialize")
}

impl From<ModelUnit> for v1::ModelUnit {
    fn from(model_unit: ModelUnit) -> Self {
        Self {
            length: model_unit.length(),
            unit: match model_unit.unit() {
                LengthUnit::Millimetres => v1::LengthUnit::Millimetres,
                LengthUnit::Centimetres => v1::LengthUnit::Centimetres,
                LengthUnit::Metres => v1::LengthUnit::Metres,
                LengthUnit::Inches => v1::LengthUnit::Inches,
            },
        }
    }
}

impl TryFrom<v1::ModelUnit> for ModelUnit {
    type Error = ModelUnitError;

    fn try_from(v1::ModelUnit { length, unit }: v1::ModelUnit) -> Result<Self, ModelUnitError> {
        let unit = match unit {
            v1::LengthUnit::Millimetres => LengthUnit::Millimetres,
            v1::LengthUnit::Centimetres => LengthUnit::Centimetres,
            v1::LengthUnit::Metres => LengthUnit::Metres,
            v1::LengthUnit::Inches => LengthUnit::Inches,
        };
        Self::new(length, unit)
    }
}

impl From<&StepFile> for v1::Step {
    fn from(step: &StepFile) -> Self {
        let (built_in, values, script) = match &step.kind {
            KindFile::Script(ScriptFile { text, old_values }) => {
                (None, old_values.clone(), Some(text.clone()))
            }
            KindFile::BuiltIn(built_in) => {
                let values = built_in.values();
                let values = values.map(|(setting, value)| (setting.name.to_string(), value));
                (Some(built_in.operation().into()), values.collect(), None)
            }
        };
        Self {
            name: step.name.clone(),
            enabled: step.enabled,
            built_in,
            values,
            script,
        }
    }
}

impl TryFrom<v1::Step> for StepFile {
    type Error = String;

    fn try_from(step: v1::Step) -> Result<Self, String> {
        let kind = match (step.script, step.built_in) {
            (Some(text), None) => KindFile::Script(ScriptFile {
                text,
                old_values: step.values,
            }),
            (None, Some(operation)) => {
                KindFile::BuiltIn(with_values(operation.into(), step.values)?)
            }
            (Some(_), Some(_)) => return Err("it has both `script` and `built_in`".into()),
            (None, None) => return Err("it has neither `script` nor `built_in`".into()),
        };
        Ok(Self {
            name: step.name,
            enabled: step.enabled,
            kind,
        })
    }
}

/// A step that does `operation`, with `values` for its settings. A setting that is missing, as it
/// is in files older than the setting, keeps its starting value.
fn with_values(operation: Operation, values: BTreeMap<String, f64>) -> Result<BuiltIn, String> {
    let mut built_in = BuiltIn::new(operation);
    for (name, value) in values {
        let set = built_in.set(&name, value);
        set.map_err(|error| error.to_string())?;
    }
    Ok(built_in)
}

impl From<Operation> for v1::Operation {
    fn from(operation: Operation) -> Self {
        match operation {
            Operation::TrueDistances => Self::TrueDistances,
            Operation::RemoveCrumbs => Self::RemoveCrumbs,
        }
    }
}

impl From<v1::Operation> for Operation {
    fn from(operation: v1::Operation) -> Self {
        match operation {
            v1::Operation::TrueDistances => Self::TrueDistances,
            v1::Operation::RemoveCrumbs => Self::RemoveCrumbs,
        }
    }
}
