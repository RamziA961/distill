//! The object file: a zip that holds `object.ron` and, if the object has a mesh, `mesh.glb`.
//! `object.ron` holds the pipeline's steps, with the source of every script they run, so the
//! file opens anywhere and needs nothing else. Other programs can unpack it and read its
//! contents. Strings in the text are written without escapes, so that scripts can be read line
//! by line.

use std::{
    collections::BTreeMap,
    hash::{Hash, Hasher},
    io::{self, Cursor, Read, Write},
    sync::Arc,
};

use distill_format::{Contents, Format, UnknownFormat};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use zip::{CompressionMethod, ZipArchive, ZipWriter, result::ZipError, write::SimpleFileOptions};

use crate::{ReadMeshError, TriangleMesh, WorkBox, WorkBoxError, mesh::MOST_TRIANGLES};

/// The file extension of object files.
pub const OBJECT_EXTENSION: &str = "distill";

/// The names of the files inside an object file.
const TEXT: &str = "object.ron";
const MESH: &str = "mesh.glb";

/// The largest size, in bytes, that a file inside an object file may unpack to. Without a limit,
/// a small zip could unpack to far more than fits in memory.
const MOST_BYTES: u64 = 3 << 30;
// Every mesh that can be read must fit, or an object could be saved and never opened again. In a
// GLB, a triangle takes at most 48 bytes, for its indices and three corners of its own.
const _: () = assert!(MOST_TRIANGLES as u64 * 48 < MOST_BYTES);

/// An object as it is saved.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectFile {
    pub steps: Vec<StepFile>,
    pub source: SourceFile,
}

/// What the pipeline's steps start from.
#[derive(Clone, Debug, PartialEq)]
pub enum SourceFile {
    /// A mesh, whatever format it was imported from. It is shared, because it is large and never
    /// changes.
    Mesh(Arc<TriangleMesh>),
    /// Nothing, in a work box of this size.
    Blank(WorkBox),
}

/// The contents of an [`ObjectFile`]'s `object.ron`. `distill_format` says how to change this so
/// that older files can still be opened.
#[derive(Serialize, Deserialize)]
struct ObjectText {
    format: u32,
    source: SourceText,
    /// The steps come last, as scripts are long.
    steps: Vec<StepFile>,
}

distill_format::first_format!(ObjectText);

/// The text of an `object.ron`.
struct Ron<'a>(&'a str);

impl Contents for Ron<'_> {
    type Error = ObjectFileError;

    fn parse<T: DeserializeOwned>(&self) -> Result<T, ObjectFileError> {
        Ok(ron::from_str(self.0)?)
    }
}

/// A [`SourceFile`], as it is written in `object.ron`.
#[derive(Serialize, Deserialize)]
enum SourceText {
    /// The name of the `.glb` file in the zip that holds the mesh.
    Mesh(String),
    Blank {
        size: f32,
    },
}

/// A step of the pipeline.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(try_from = "FlatStep", into = "FlatStep")]
pub struct StepFile {
    pub name: Option<String>,
    pub enabled: bool,
    pub kind: KindFile,
}

/// What a step runs: a script or a built-in operation.
#[derive(Clone, Debug, PartialEq)]
pub enum KindFile {
    Script(ScriptFile),
    BuiltIn(BuiltIn),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptFile {
    pub text: String,
    /// Values of the script's parameters, by name, which take precedence over those in its text.
    /// Only objects saved before 2026-12-26 have them, and they are written into the text when
    /// the object is opened.
    pub old_values: BTreeMap<String, f64>,
}

/// A [`StepFile`] as it is written, with either `script` or `built_in` set.
#[derive(Serialize, Deserialize)]
struct FlatStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default = "enabled")]
    enabled: bool,
    #[serde(default, with = "bare", skip_serializing_if = "Option::is_none")]
    built_in: Option<Operation>,
    /// The values of a built-in step's settings, or a script's [`ScriptFile::old_values`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    values: BTreeMap<String, f64>,
    /// The script comes last, so that a step's settings can be read before it.
    #[serde(default, with = "bare", skip_serializing_if = "Option::is_none")]
    script: Option<String>,
}

/// Writes an optional field as its value alone, without RON's `Some`. It must have a value.
mod bare {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(super) fn serialize<T: Serialize, S: Serializer>(
        value: &Option<T>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        value
            .as_ref()
            .expect("left out when none")
            .serialize(serializer)
    }

    pub(super) fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<T>, D::Error> {
        T::deserialize(deserializer).map(Some)
    }
}

impl From<StepFile> for FlatStep {
    fn from(
        StepFile {
            name,
            enabled,
            kind,
        }: StepFile,
    ) -> Self {
        let (built_in, values, script) = match kind {
            KindFile::Script(ScriptFile { text, old_values }) => (None, old_values, Some(text)),
            KindFile::BuiltIn(built_in) => {
                let values = built_in
                    .values()
                    .map(|(s, value)| (s.name.to_string(), value));
                (Some(built_in.operation), values.collect(), None)
            }
        };
        Self {
            name,
            enabled,
            built_in,
            values,
            script,
        }
    }
}

impl TryFrom<FlatStep> for StepFile {
    type Error = String;

    fn try_from(flat: FlatStep) -> Result<Self, Self::Error> {
        let values = flat.values;
        let kind = match (flat.script, flat.built_in) {
            (Some(text), None) => KindFile::Script(ScriptFile {
                text,
                old_values: values,
            }),
            (None, Some(operation)) => {
                // A setting that is missing, as it is in files older than the setting, keeps its
                // starting value.
                let mut built_in = BuiltIn::new(operation);
                for (name, value) in values {
                    built_in.set(&name, value).map_err(|e| e.to_string())?;
                }
                KindFile::BuiltIn(built_in)
            }
            (Some(_), Some(_)) => return Err("a step has both `script` and `built_in`".into()),
            (None, None) => return Err("a step has neither `script` nor `built_in`".into()),
        };
        Ok(Self {
            name: flat.name,
            enabled: flat.enabled,
            kind,
        })
    }
}

/// What a built-in step does. These are operations that a script cannot do, as a script works on
/// each point separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Operation {
    /// Measures every distance again from the surface that the steps before left, without moving
    /// that surface. See `TrueDistances` in `distill_gpu`.
    TrueDistances,
    /// Removes separate pieces of the solid that are small compared to the largest one. See
    /// `RemoveCrumbs` in `distill_gpu`.
    RemoveCrumbs,
}

impl Operation {
    /// The name of a step with this operation, unless it is given another.
    pub fn name(self) -> &'static str {
        match self {
            Self::TrueDistances => "true distances",
            Self::RemoveCrumbs => "remove crumbs",
        }
    }

    /// The settings that a step with this operation has.
    pub fn settings(self) -> &'static [Setting] {
        match self {
            Self::TrueDistances => &[],
            Self::RemoveCrumbs => &[Setting {
                name: PERCENT,
                about: "Pieces with less than this percentage of the largest one's volume are \
                        removed. At 100, only the largest stays.",
                start: 1.0,
                min: 0.0,
                max: 100.0,
            }],
        }
    }
}

/// The name of the setting that [`Operation::RemoveCrumbs`] has.
pub const PERCENT: &str = "percent";

/// A value that can be set on a built-in step, like a parameter of a script.
#[derive(Debug, PartialEq)]
pub struct Setting {
    pub name: &'static str,
    /// What the setting does, described for users.
    pub about: &'static str,
    /// The setting's value in a new step.
    pub start: f64,
    pub min: f64,
    pub max: f64,
}

/// A built-in step's operation, and a value for each of its settings.
#[derive(Clone, Debug, PartialEq)]
pub struct BuiltIn {
    operation: Operation,
    /// One value for each of [`Operation::settings`], in the same order.
    values: Vec<f64>,
}

/// The reasons a built-in step's value could not be set.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum SettingError {
    #[error("{0} has no value named `{1}`")]
    Unknown(&'static str, String),
    #[error("`{name}` cannot be {value}: it goes from {min} to {max}")]
    PastLimits {
        name: &'static str,
        value: f64,
        min: f64,
        max: f64,
    },
}

impl BuiltIn {
    /// A step that does `operation`, with the values of a new step.
    pub fn new(operation: Operation) -> Self {
        let values = operation.settings().iter().map(|s| s.start).collect();
        Self { operation, values }
    }

    pub fn operation(&self) -> Operation {
        self.operation
    }

    /// Each of the step's settings, with its value.
    pub fn values(&self) -> impl Iterator<Item = (&'static Setting, f64)> {
        let values = self.values.iter().copied();
        self.operation.settings().iter().zip(values)
    }

    /// The value of the setting `name`, if the step has that setting.
    pub fn value(&self, name: &str) -> Option<f64> {
        let mut values = self.values();
        values.find_map(|(setting, value)| (setting.name == name).then_some(value))
    }

    /// Sets the setting `name`, or returns an error if `value` is outside the setting's limits.
    pub fn set(&mut self, name: &str, value: f64) -> Result<(), SettingError> {
        let settings = self.operation.settings();
        let Some(index) = settings.iter().position(|setting| setting.name == name) else {
            return Err(SettingError::Unknown(self.operation.name(), name.into()));
        };
        let &Setting { name, min, max, .. } = &settings[index];
        if !(min..=max).contains(&value) {
            return Err(SettingError::PastLimits {
                name,
                value,
                min,
                max,
            });
        }
        self.values[index] = value;
        Ok(())
    }
}

impl Hash for BuiltIn {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.operation.hash(state);
        for value in &self.values {
            value.to_bits().hash(state);
        }
    }
}

/// The label of a step wherever steps are listed. This is the `name` it was given, or, if that
/// is blank, the name of its operation if it is built in. It is `None` for a script with no
/// name.
pub fn step_label(name: Option<&str>, operation: Option<Operation>) -> Option<&str> {
    name.map(str::trim)
        .filter(|name| !name.is_empty())
        .or_else(|| operation.map(Operation::name))
}

impl StepFile {
    /// A step that runs the script `text`, named `name` if one is given.
    pub fn of_script(name: Option<&str>, text: &str) -> Self {
        Self {
            name: name.map(str::to_string),
            enabled: true,
            kind: KindFile::Script(ScriptFile {
                text: text.to_string(),
                ..ScriptFile::default()
            }),
        }
    }

    /// The step's script, if it runs one.
    pub fn script(&self) -> Option<&ScriptFile> {
        match &self.kind {
            KindFile::Script(script) => Some(script),
            KindFile::BuiltIn(_) => None,
        }
    }

    /// The step's script, if it runs one, so that it can be changed.
    pub fn script_mut(&mut self) -> Option<&mut ScriptFile> {
        match &mut self.kind {
            KindFile::Script(script) => Some(script),
            KindFile::BuiltIn(_) => None,
        }
    }

    /// The step's label, as given by [`step_label`].
    pub fn label(&self) -> Option<&str> {
        let operation = match &self.kind {
            KindFile::Script(_) => None,
            KindFile::BuiltIn(built_in) => Some(built_in.operation),
        };
        step_label(self.name.as_deref(), operation)
    }
}

fn enabled() -> bool {
    true
}

/// The reasons an object file could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum ObjectFileError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("not an object file: {0}")]
    Zip(#[from] ZipError),
    #[error("the object's {TEXT} is not text")]
    NotText,
    #[error("the object's {TEXT} cannot be read: {0}")]
    Ron(#[from] ron::error::SpannedError),
    #[error(transparent)]
    Format(#[from] UnknownFormat),
    #[error("the object's {0} is too large")]
    TooLarge(String),
    #[error("the mesh cannot be read: {0}")]
    Mesh(#[from] ReadMeshError),
    #[error(transparent)]
    WorkBox(#[from] WorkBoxError),
}

impl ObjectFile {
    pub fn read(bytes: &[u8]) -> Result<Self, ObjectFileError> {
        let mut zip = ZipArchive::new(Cursor::new(bytes))?;
        let text = unpack(&mut zip, TEXT)?;
        let text = str::from_utf8(&text).map_err(|_| ObjectFileError::NotText)?;
        Self::from_parts(text, |name| unpack(&mut zip, name))
    }

    pub fn write(&self) -> Result<Vec<u8>, ObjectFileError> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file(TEXT, options)?;
        zip.write_all(self.text().as_bytes())?;
        if let SourceFile::Mesh(mesh) = &self.source {
            zip.start_file(MESH, options)?;
            mesh.write_glb(&mut zip)?;
        }
        Ok(zip.finish()?.into_inner())
    }

    /// Makes the object from `text`, which is what [`Self::text`] gives. If the object has a
    /// mesh, `file` is called with the name of its `.glb` and returns that file's contents.
    pub fn from_parts(
        text: &str,
        file: impl FnOnce(&str) -> Result<Vec<u8>, ObjectFileError>,
    ) -> Result<Self, ObjectFileError> {
        #[derive(Deserialize)]
        struct Number {
            format: u32,
        }
        let Number { format } = ron::from_str(text)?;
        let ObjectText { source, steps, .. } = distill_format::read(format, &Ron(text))?;
        let source = match source {
            SourceText::Mesh(name) => {
                let alone = |_: &str| Err(io::Error::other("a mesh in an object is one file"));
                let mesh = TriangleMesh::read_gltf(&file(&name)?, alone)?;
                SourceFile::Mesh(Arc::new(mesh))
            }
            SourceText::Blank { size } => SourceFile::Blank(WorkBox::new(size)?),
        };
        Ok(Self { steps, source })
    }

    /// The whole object as text, except its mesh, which the text only names.
    pub fn text(&self) -> String {
        let text = ObjectText {
            format: ObjectText::NUMBER,
            source: match &self.source {
                SourceFile::Mesh(_) => SourceText::Mesh(MESH.into()),
                SourceFile::Blank(work_box) => SourceText::Blank {
                    size: work_box.side(),
                },
            },
            steps: self.steps.clone(),
        };
        let config = ron::ser::PrettyConfig::new().escape_strings(false);
        // This is plain data, which RON can always write.
        ron::ser::to_string_pretty(&text, config).expect("objects serialize")
    }
}

/// The contents of the file `name` in `zip`.
fn unpack(zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<Vec<u8>, ObjectFileError> {
    let mut bytes = Vec::new();
    // The size that a zip states cannot be trusted.
    let file = zip.by_name(name)?;
    file.take(MOST_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MOST_BYTES {
        return Err(ObjectFileError::TooLarge(name.into()));
    }
    Ok(bytes)
}

impl SourceFile {
    /// Whether this is the same source as `other`. The triangles of two meshes are not compared,
    /// so two meshes that were read separately count as different.
    pub fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Mesh(mesh), Self::Mesh(other)) => Arc::ptr_eq(mesh, other),
            (Self::Blank(work_box), Self::Blank(other)) => work_box == other,
            _ => false,
        }
    }

    /// The size of the work box, if there is no mesh.
    pub fn box_size(&self) -> Option<f32> {
        match self {
            Self::Mesh(_) => None,
            Self::Blank(work_box) => Some(work_box.side()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRIANGLE: &str = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";

    fn step(name: Option<&str>, script: &str) -> StepFile {
        StepFile::of_script(name, script)
    }

    fn object(steps: Vec<StepFile>) -> ObjectFile {
        ObjectFile {
            steps,
            source: triangle(),
        }
    }

    fn triangle() -> SourceFile {
        SourceFile::Mesh(Arc::new(TriangleMesh::read_obj(TRIANGLE).unwrap()))
    }

    /// An object file that contains `text` and no mesh.
    fn of_text(text: &str) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(TEXT, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn an_object_reads_back_as_written() {
        let mut values = step(
            Some("grow"),
            "fn sdf(p: vec3<f32>, d: f32) -> f32 {\n    return d - amount;\n}\n",
        );
        values
            .script_mut()
            .unwrap()
            .old_values
            .insert("amount".into(), 0.25);
        let mut off = step(
            None,
            "// \"quoted\", a \\ and a \"# in a comment\nfn sdf() {}\n",
        );
        off.enabled = false;
        let written = object(vec![values, off, step(None, "")]);
        assert_eq!(
            ObjectFile::read(&written.write().unwrap()).unwrap(),
            written
        );
    }

    #[test]
    fn an_object_without_a_mesh_reads_back_as_written() {
        let blank = ObjectFile {
            steps: vec![step(None, "s"), true_distances()],
            source: SourceFile::Blank(WorkBox::new(3.5).unwrap()),
        };
        assert_eq!(ObjectFile::read(&blank.write().unwrap()).unwrap(), blank);
    }

    #[test]
    fn scripts_are_written_line_by_line() {
        let text = (object(vec![step(None, "line one\nline two\n")])).text();
        assert!(text.contains("\nline two\n"), "{text}");
    }

    /// Other programs can read the mesh once the zip is unpacked.
    #[test]
    fn the_mesh_is_a_glb() {
        let written = object(Vec::new()).write().unwrap();
        let mut zip = ZipArchive::new(Cursor::new(&written[..])).unwrap();
        let glb = unpack(&mut zip, "mesh.glb").unwrap();
        let mesh = TriangleMesh::read_gltf(&glb, |_| unreachable!()).unwrap();
        assert_eq!(SourceFile::Mesh(Arc::new(mesh)), triangle());
    }

    #[test]
    fn an_object_whose_mesh_is_not_there_is_refused() {
        let file = of_text("(format: 1, source: Mesh(\"mesh.glb\"), steps: [])");
        assert!(matches!(
            ObjectFile::read(&file),
            Err(ObjectFileError::Zip(_))
        ));
    }

    #[test]
    fn defaults_are_left_out() {
        let text = (object(vec![step(None, "s")])).text();
        assert!(!text.contains("name"), "{text}");
        assert!(!text.contains("values"), "{text}");
        let file = of_text("(format: 1, source: Blank(size: 2.0), steps: [(script: \"s\")])");
        assert!(ObjectFile::read(&file).unwrap().steps[0].enabled);
    }

    #[test]
    fn a_work_box_without_a_size_is_refused() {
        let file = of_text("(format: 1, source: Blank(size: 0.0), steps: [])");
        assert!(matches!(
            ObjectFile::read(&file),
            Err(ObjectFileError::WorkBox(_))
        ));
    }

    #[test]
    fn a_newer_format_is_refused_for_its_version_not_its_fields() {
        let file = of_text("(format: 2, something_new: true)");
        assert!(matches!(
            ObjectFile::read(&file),
            Err(ObjectFileError::Format(UnknownFormat::Newer {
                found: 2,
                ..
            }))
        ));
    }

    fn true_distances() -> StepFile {
        StepFile {
            name: None,
            enabled: true,
            kind: KindFile::BuiltIn(BuiltIn::new(Operation::TrueDistances)),
        }
    }

    #[test]
    fn a_built_in_step_keeps_its_values() {
        let read = |text: &str| ron::from_str::<StepFile>(text);
        let percent = |step: &StepFile| match &step.kind {
            KindFile::BuiltIn(built_in) => built_in.value(PERCENT),
            KindFile::Script(_) => None,
        };
        let step = read("(built_in: RemoveCrumbs, values: {\"percent\": 5.0})").unwrap();
        assert_eq!(percent(&step), Some(5.0));
        assert_eq!(read(&ron::to_string(&step).unwrap()).unwrap(), step);
        let before_it_had_one = read("(built_in: RemoveCrumbs)").unwrap();
        assert_eq!(percent(&before_it_had_one), Some(1.0));
        for wrong in [
            "{\"percent\": 101.0}",
            "{\"percent\": NaN}",
            "{\"amount\": 1.0}",
        ] {
            let step = read(&format!("(built_in: RemoveCrumbs, values: {wrong})"));
            assert!(step.is_err(), "{wrong}: {step:?}");
        }
    }

    #[test]
    fn a_step_is_a_script_or_built_in_and_not_both() {
        for step in [
            "(enabled: true)",
            "(built_in: TrueDistances, script: \"s\")",
            "(built_in: TrueDistances, values: {\"amount\": 1.0})",
        ] {
            let read = ron::from_str::<StepFile>(step);
            assert!(read.is_err(), "{step}: {read:?}");
        }
    }

    #[test]
    fn what_is_not_an_object_is_refused() {
        assert!(matches!(
            ObjectFile::read(b"v 0 0 0"),
            Err(ObjectFileError::Zip(_))
        ));
        assert!(matches!(
            ObjectFile::read(&of_text("v 0 0 0")),
            Err(ObjectFileError::Ron(_))
        ));
    }
}
