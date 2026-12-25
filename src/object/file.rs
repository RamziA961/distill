//! The object file: one RON text file holding a model's mesh, or that it has none, its
//! pipeline's steps and the source of every script they run, so it opens anywhere with
//! nothing else. Strings are written as they are, not escaped, so scripts and the mesh read
//! line by line and diff well.

use std::{
    collections::BTreeMap,
    path::{Component, Path},
};

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Mesh, PrimitiveTopology},
    prelude::*,
};
use distill_bevy::{
    Operation, Pipeline, PipelineStep, ScriptSource, StepKind, StepScript, WorkBox, step_label,
};
use distill_core::{ReadMeshError, TriangleMesh};
use serde::{Deserialize, Serialize};

use crate::files;

/// The extension of object files.
pub const OBJECT_EXTENSION: &str = "distill.ron";

/// The version of the format an object with a mesh is written in. An object is written in the
/// oldest version that holds it, so older apps still open every object they can. Files of a
/// version not known are refused, not guessed at.
const MESH_FORMAT: u32 = 1;
/// Of an object without a mesh.
const BLANK_FORMAT: u32 = 2;
/// Of an object with a built-in step.
const BUILT_IN_FORMAT: u32 = 3;
/// The newest version, which this app reads up to.
const LATEST_FORMAT: u32 = BUILT_IN_FORMAT;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ObjectFile {
    pub format: u32,
    pub steps: Vec<StepFile>,
    /// Last, as a mesh is by far the longest.
    #[serde(rename = "mesh")]
    pub source: SourceFile,
}

/// What the steps start from.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum SourceFile {
    /// A mesh: the text of an OBJ file, kept as it was read so saving writes it back
    /// unchanged. Meshes of other formats are turned into one as they are imported.
    Obj(String),
    /// Nothing, in a work box `size` model units a side.
    Blank { size: f32 },
}

/// A [`SourceFile`] loaded.
#[derive(Debug)]
pub enum Source {
    Mesh(Box<Mesh>),
    Blank(WorkBox),
}

/// A step of the pipeline.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(try_from = "FlatStep", into = "FlatStep")]
pub struct StepFile {
    pub name: Option<String>,
    pub enabled: bool,
    pub kind: KindFile,
}

/// What a step runs: a [`StepKind`] with its script's source.
#[derive(Clone, Debug, PartialEq)]
pub enum KindFile {
    Script(ScriptFile),
    BuiltIn(Operation),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptFile {
    pub values: BTreeMap<String, f64>,
    pub text: String,
}

/// A [`StepFile`] as it is written: with a script and its values, or `built_in`.
#[derive(Serialize, Deserialize)]
struct FlatStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default = "enabled")]
    enabled: bool,
    #[serde(default, with = "bare", skip_serializing_if = "Option::is_none")]
    built_in: Option<Operation>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    values: BTreeMap<String, f64>,
    /// Last, so a step's settings come before its long script.
    #[serde(default, with = "bare", skip_serializing_if = "Option::is_none")]
    script: Option<String>,
}

/// Writes an optional field that is there as its value alone, without RON's `Some`.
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
            KindFile::Script(ScriptFile { values, text }) => (None, values, Some(text)),
            KindFile::BuiltIn(operation) => (Some(operation), BTreeMap::new(), None),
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
    type Error = &'static str;

    fn try_from(flat: FlatStep) -> Result<Self, Self::Error> {
        let values = flat.values;
        let kind = match (flat.script, flat.built_in) {
            (Some(text), None) => KindFile::Script(ScriptFile { values, text }),
            (None, Some(operation)) if values.is_empty() => KindFile::BuiltIn(operation),
            (None, Some(_)) => return Err("a built-in step has no values"),
            (Some(_), Some(_)) => return Err("a step has both `script` and `built_in`"),
            (None, None) => return Err("a step has neither `script` nor `built_in`"),
        };
        Ok(Self {
            name: flat.name,
            enabled: flat.enabled,
            kind,
        })
    }
}

impl StepFile {
    /// Its script, if it runs one.
    pub fn script(&self) -> Option<&ScriptFile> {
        match &self.kind {
            KindFile::Script(script) => Some(script),
            KindFile::BuiltIn(_) => None,
        }
    }

    /// What it goes by, as [`PipelineStep::label`] has it.
    pub fn label(&self) -> Option<&str> {
        let operation = match &self.kind {
            KindFile::Script(_) => None,
            KindFile::BuiltIn(operation) => Some(*operation),
        };
        step_label(self.name.as_deref(), operation)
    }

    /// The step it describes, whose script, if it runs one, `source` gives the asset of.
    pub fn step(&self, source: impl FnOnce(&ScriptFile) -> Handle<ScriptSource>) -> PipelineStep {
        PipelineStep {
            name: self.name.clone(),
            enabled: self.enabled,
            kind: match &self.kind {
                KindFile::Script(script) => StepKind::Script(StepScript {
                    source: source(script),
                    values: script.values.clone().into_iter().collect(),
                }),
                KindFile::BuiltIn(operation) => StepKind::BuiltIn(*operation),
            },
        }
    }
}

#[cfg(test)]
impl StepFile {
    /// A step running the script `text`.
    pub fn of_script(name: Option<&str>, text: &str) -> Self {
        Self {
            name: name.map(str::to_string),
            enabled: true,
            kind: KindFile::Script(ScriptFile {
                text: text.to_string(),
                ..default()
            }),
        }
    }

    /// Its script to change, which it must run.
    pub fn script_mut(&mut self) -> &mut ScriptFile {
        match &mut self.kind {
            KindFile::Script(script) => script,
            KindFile::BuiltIn(_) => panic!("the step is built in"),
        }
    }
}

fn enabled() -> bool {
    true
}

#[derive(Debug, thiserror::Error)]
pub enum ObjectError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("not an object file: {0}")]
    Ron(#[from] ron::error::SpannedError),
    #[error("written in format {0}, but only formats up to {LATEST_FORMAT} can be read")]
    Format(u32),
    #[error("the mesh is not text")]
    NotText,
    #[error("the mesh cannot be read: {0}")]
    Mesh(#[from] ReadMeshError),
    #[error(
        "the work box's size, {0}, must be from {min} to {max}",
        min = WorkBox::SIDES.start(),
        max = WorkBox::SIDES.end()
    )]
    BoxSize(f32),
    #[error("a script has not loaded yet")]
    ScriptNotLoaded,
}

impl ObjectFile {
    pub fn new(source: SourceFile, steps: Vec<StepFile>) -> Self {
        let built_in = |step: &StepFile| matches!(step.kind, KindFile::BuiltIn(_));
        let format = match source {
            _ if steps.iter().any(built_in) => BUILT_IN_FORMAT,
            SourceFile::Obj(_) => MESH_FORMAT,
            SourceFile::Blank { .. } => BLANK_FORMAT,
        };
        Self {
            format,
            steps,
            source,
        }
    }

    pub fn read(text: &str) -> Result<Self, ObjectError> {
        // The format is checked first, so a newer file is refused for its version rather
        // than for a field this version does not know.
        #[derive(Deserialize)]
        struct Format {
            format: u32,
        }
        let Format { format } = ron::from_str(text)?;
        if !(MESH_FORMAT..=LATEST_FORMAT).contains(&format) {
            return Err(ObjectError::Format(format));
        }
        Ok(ron::from_str(text)?)
    }

    pub fn write(&self) -> String {
        let config = ron::ser::PrettyConfig::new().escape_strings(false);
        // Only plain data, which RON always writes.
        ron::ser::to_string_pretty(self, config).expect("object files serialize")
    }
}

impl SourceFile {
    /// The mesh file called `path`, holding `bytes`: an STL or a glTF if named as one, or else
    /// an OBJ. A glTF's other files are read from beside it.
    pub fn import(path: &Path, bytes: Vec<u8>) -> Result<Self, ObjectError> {
        let is = |extension: &str| {
            let named = path.extension();
            named.is_some_and(|named| named.eq_ignore_ascii_case(extension))
        };
        let mesh = if is("stl") {
            Some(TriangleMesh::read_stl(&bytes)?)
        } else if is("glb") || is("gltf") {
            let folder = path.parent().unwrap_or(Path::new(""));
            let read = |file: &str| read_beside(folder, file);
            Some(TriangleMesh::read_gltf(&bytes, read)?)
        } else {
            None
        };
        let obj = match mesh {
            Some(mesh) => {
                let mut obj = Vec::new();
                mesh.write_obj(&mut obj)?;
                obj
            }
            None => bytes,
        };
        String::from_utf8(obj)
            .map(Self::Obj)
            .map_err(|_| ObjectError::NotText)
    }

    /// What it is in the app.
    pub fn load(&self) -> Result<Source, ObjectError> {
        Ok(match self {
            Self::Obj(text) => {
                let mesh = TriangleMesh::read_obj(text)?;
                Source::Mesh(Box::new(shaded(&mesh)))
            }
            Self::Blank { size } => {
                Source::Blank(WorkBox::new(*size).ok_or(ObjectError::BoxSize(*size))?)
            }
        })
    }

    /// Its work box's size, if it has no mesh.
    pub fn box_size(&self) -> Option<f32> {
        match self {
            Self::Obj(_) => None,
            Self::Blank { size } => Some(*size),
        }
    }
}

/// The file a mesh in `folder` names as `file`. The mesh may be from anyone, so only a plain
/// file in the folder or one under it is read: not a device, nor a path to another machine.
fn read_beside(folder: &Path, file: &str) -> std::io::Result<Vec<u8>> {
    let inside = |part| matches!(part, Component::Normal(_) | Component::CurDir);
    if !files::ON_DISK {
        return Err(std::io::Error::other(
            "a browser gives only the file picked; a .glb holds everything in one",
        ));
    }
    let path = folder.join(file);
    if !Path::new(file).components().all(inside) {
        return Err(std::io::Error::other("it is outside the mesh's folder"));
    }
    if !std::fs::metadata(&path)?.is_file() {
        return Err(std::io::Error::other("it is not a plain file"));
    }
    std::fs::read(path)
}

/// The angle between two triangles, in radians, past which the edge they share is drawn sharp.
const SHARPEST: f32 = std::f32::consts::FRAC_PI_3;

/// `mesh` as Bevy draws it, each triangle with corners of its own, as edges are shaded by.
fn shaded(mesh: &TriangleMesh) -> Mesh {
    let positions: Vec<_> = mesh
        .iter_triangles()
        .flat_map(|t| [t.a, t.b, t.c])
        .collect();
    let normals = mesh.corner_normals(SHARPEST).into_flattened();
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
}

/// `pipeline`'s steps as written in a file, or an error if a script has not loaded.
pub fn steps_of(
    pipeline: &Pipeline,
    sources: &Assets<ScriptSource>,
) -> Result<Vec<StepFile>, ObjectError> {
    pipeline
        .steps
        .iter()
        .map(|step| {
            let kind = match &step.kind {
                StepKind::Script(script) => {
                    let source = sources.get(&script.source);
                    KindFile::Script(ScriptFile {
                        values: script.values.iter().cloned().collect(),
                        text: source.ok_or(ObjectError::ScriptNotLoaded)?.text.clone(),
                    })
                }
                StepKind::BuiltIn(operation) => KindFile::BuiltIn(*operation),
            };
            Ok(StepFile {
                name: step.name.clone(),
                enabled: step.enabled,
                kind,
            })
        })
        .collect()
}

/// A pipeline of `steps`, each with a new script asset of its own.
pub fn pipeline_of(steps: &[StepFile], sources: &mut Assets<ScriptSource>) -> Pipeline {
    Pipeline {
        steps: steps
            .iter()
            .map(|step| step.step(|script| sources.add(ScriptSource::new(script.text.clone()))))
            .collect(),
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
        ObjectFile::new(SourceFile::Obj(TRIANGLE.to_string()), steps)
    }

    #[test]
    fn an_object_reads_back_as_written() {
        let mut values = step(
            Some("grow"),
            "fn sdf(p: vec3<f32>, d: f32) -> f32 {\n    return d - amount;\n}\n",
        );
        values.script_mut().values.insert("amount".into(), 0.25);
        let mut off = step(
            None,
            "// \"quoted\", a \\ and a \"# in a comment\nfn sdf() {}\n",
        );
        off.enabled = false;
        let written = object(vec![values, off, step(None, "")]);
        assert_eq!(ObjectFile::read(&written.write()).unwrap(), written);
    }

    #[test]
    fn scripts_and_the_mesh_are_written_line_by_line() {
        let text = object(vec![step(None, "line one\nline two\n")]).write();
        assert!(text.contains("\nline two\n"), "{text}");
        assert!(text.contains("\nv 1 0 0\n"), "{text}");
    }

    /// An STL is kept as the text of an OBJ, so it is saved as any mesh is, whatever the case
    /// of its extension.
    #[test]
    fn an_stl_is_imported_as_an_obj() {
        let mut stl = Vec::new();
        let mesh = TriangleMesh::read_obj(TRIANGLE).unwrap();
        mesh.write_stl(&mut stl).unwrap();
        for name in ["part.stl", "PART.STL"] {
            let source = SourceFile::import(Path::new(name), stl.clone()).unwrap();
            assert_eq!(source, SourceFile::Obj(TRIANGLE.into()), "{name}");
        }
        let source = SourceFile::import(Path::new("part.obj"), TRIANGLE.into()).unwrap();
        assert_eq!(source, SourceFile::Obj(TRIANGLE.into()));
    }

    #[test]
    fn defaults_are_left_out() {
        let text = object(vec![step(None, "s")]).write();
        assert!(!text.contains("name"), "{text}");
        assert!(!text.contains("values"), "{text}");
        let read = ObjectFile::read(&text.replace("enabled: true,", "")).unwrap();
        assert!(read.steps[0].enabled);
    }

    #[test]
    fn another_format_is_refused() {
        let text = object(Vec::new()).write().replace("format: 1", "format: 4");
        assert!(matches!(
            ObjectFile::read(&text),
            Err(ObjectError::Format(4))
        ));
    }

    #[test]
    fn a_newer_format_is_refused_for_its_version_not_its_fields() {
        let text = "(format: 4, something_new: true)";
        assert!(matches!(
            ObjectFile::read(text),
            Err(ObjectError::Format(4))
        ));
    }

    /// Apps from before objects without a mesh refuse one for its version, and still open
    /// those with a mesh.
    #[test]
    fn only_an_object_without_a_mesh_is_in_the_newer_format() {
        assert!(object(Vec::new()).write().contains("format: 1"));
        let blank = ObjectFile::new(SourceFile::Blank { size: 3.5 }, vec![step(None, "s")]);
        let text = blank.write();
        assert!(text.contains("format: 2"), "{text}");
        assert_eq!(ObjectFile::read(&text).unwrap(), blank);
    }

    fn true_distances() -> StepFile {
        StepFile {
            name: None,
            enabled: true,
            kind: KindFile::BuiltIn(Operation::TrueDistances),
        }
    }

    /// Apps from before built-in steps refuse an object with one for its version.
    #[test]
    fn a_built_in_step_is_written_in_the_newest_format() {
        let written = object(vec![step(None, "s"), true_distances()]);
        let text = written.write();
        assert!(text.contains("format: 3"), "{text}");
        assert!(text.contains("built_in: TrueDistances"), "{text}");
        assert_eq!(ObjectFile::read(&text).unwrap(), written);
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
    fn a_work_box_without_a_size_is_refused() {
        assert!(matches!(
            SourceFile::Blank { size: 0.0 }.load(),
            Err(ObjectError::BoxSize(_))
        ));
    }

    #[test]
    fn text_that_is_not_an_object_is_refused() {
        assert!(matches!(
            ObjectFile::read("v 0 0 0"),
            Err(ObjectError::Ron(_))
        ));
    }

    #[test]
    fn the_mesh_becomes_a_bevy_mesh() {
        let source = SourceFile::Obj(TRIANGLE.to_string()).load().unwrap();
        assert!(matches!(source, Source::Mesh(mesh) if mesh.count_vertices() == 3));
    }

    #[test]
    fn a_mesh_reads_no_file_outside_its_folder() {
        let crate_folder = Path::new(env!("CARGO_MANIFEST_DIR"));
        let read = |file: &str| read_beside(&crate_folder.join("src"), file);
        assert!(read("main.rs").is_ok() && read("./object/file.rs").is_ok());
        let absolute = crate_folder.join("src/main.rs");
        for file in [
            "../Cargo.toml",
            "object/../main.rs",
            "object",
            absolute.to_str().unwrap(),
        ] {
            assert!(read(file).is_err(), "{file}");
        }
    }

    /// A `.gltf` leaves its positions in a file beside it.
    #[test]
    fn a_gltf_is_imported_with_the_files_beside_it() {
        let folder = std::env::temp_dir().join(format!("distill-gltf-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mesh = TriangleMesh::read_obj(TRIANGLE).unwrap();
        let numbers = mesh
            .positions
            .iter()
            .flat_map(|position| position.to_array());
        let bytes: Vec<u8> = numbers.flat_map(f32::to_le_bytes).collect();
        std::fs::write(folder.join("part.bin"), bytes).unwrap();
        let gltf = r#"{
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}],
            "bufferViews": [{"buffer": 0, "byteLength": 36}],
            "buffers": [{"uri": "part.bin", "byteLength": 36}]
        }"#;
        let import = || SourceFile::import(&folder.join("part.GLTF"), gltf.into());
        let imported = import();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(imported.unwrap(), SourceFile::Obj(TRIANGLE.into()));
        assert!(matches!(
            import(),
            Err(ObjectError::Mesh(ReadMeshError::File { .. }))
        ));
    }

    #[test]
    fn a_mesh_that_is_not_text_is_refused() {
        assert!(matches!(
            SourceFile::import(Path::new("part.obj"), vec![0xff, 0xfe]),
            Err(ObjectError::NotText)
        ));
    }

    #[test]
    fn a_pipeline_round_trips_through_its_steps() {
        let mut sources = Assets::<ScriptSource>::default();
        let mut grow = step(Some("grow"), "a");
        grow.script_mut().values.insert("amount".into(), 0.5);
        grow.enabled = false;
        let steps = vec![grow, true_distances(), step(None, "b")];
        let pipeline = pipeline_of(&steps, &mut sources);
        assert_eq!(steps_of(&pipeline, &sources).unwrap(), steps);
    }

    /// Example and benchmark objects must keep opening as the format and the scripts'
    /// library change.
    #[test]
    fn the_example_and_benchmark_objects_open() {
        for folder in ["objects", "benchmark"] {
            let dir = format!("{}/assets/{folder}", env!("CARGO_MANIFEST_DIR"));
            let mut opened = 0;
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                let text = std::fs::read_to_string(&path).unwrap();
                let object =
                    ObjectFile::read(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                object.source.load().unwrap();
                for script in object.steps.iter().filter_map(StepFile::script) {
                    distill_gpu::Script::compile(&script.text)
                        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                }
                opened += 1;
            }
            assert!(opened > 0, "no objects in {dir}");
        }
    }

    #[test]
    fn every_step_gets_a_script_of_its_own() {
        let mut sources = Assets::<ScriptSource>::default();
        let pipeline = pipeline_of(&[step(None, "same"), step(None, "same")], &mut sources);
        let script = |step: usize| &pipeline.steps[step].script().unwrap().source;
        assert_ne!(script(0), script(1));
    }
}
