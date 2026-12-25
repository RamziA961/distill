//! The object file: a zip holding `object.ron`, the pipeline's steps with the source of every
//! script they run, and the mesh, if it has one, as `mesh.glb`. So it opens anywhere with
//! nothing else, and other programs can unpack it and read what is in it. Strings in the text
//! are written as they are, not escaped, so scripts read line by line.

use std::{
    collections::BTreeMap,
    io::{self, Cursor, Read, Write},
    path::{Component, Path},
    sync::Arc,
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
use zip::{CompressionMethod, ZipArchive, ZipWriter, result::ZipError, write::SimpleFileOptions};

use crate::files;

/// The extension of object files.
pub const OBJECT_EXTENSION: &str = "distill";

/// The version of the format, which goes up when an older app could not read what is written.
/// Files of a newer version are refused, not guessed at.
const FORMAT: u32 = 1;

/// The files in an object file.
const TEXT: &str = "object.ron";
const MESH: &str = "mesh.glb";

/// The most a file in an object file may unpack to, in bytes: far past any mesh that can be
/// worked on. A small zip can unpack to far more than memory holds.
const MOST_BYTES: u64 = 1 << 31;

/// An object as it is saved.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectFile {
    pub steps: Vec<StepFile>,
    pub source: SourceFile,
}

/// What the steps start from.
#[derive(Clone, Debug, PartialEq)]
pub enum SourceFile {
    /// A mesh, whatever format it was imported from. Shared, as it is large and never changes.
    Mesh(Arc<TriangleMesh>),
    /// Nothing, in a work box `size` model units a side.
    Blank { size: f32 },
}

/// An [`ObjectFile`]'s text.
#[derive(Serialize, Deserialize)]
struct ObjectText {
    format: u32,
    source: SourceText,
    /// Last, as scripts are long.
    steps: Vec<StepFile>,
}

/// A [`SourceFile`] in an object's text.
#[derive(Serialize, Deserialize)]
enum SourceText {
    /// The name of the file beside the text that holds the mesh, a `.glb`.
    Mesh(String),
    Blank {
        size: f32,
    },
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
    Zip(#[from] ZipError),
    #[error("the object's {TEXT} cannot be read: {0}")]
    Ron(#[from] ron::error::SpannedError),
    #[error("written in format {0}, but only formats up to {FORMAT} can be read")]
    Format(u32),
    #[error("the object's {0} is too large")]
    TooLarge(String),
    #[error("it is an object from an older version of distill, which can no longer be opened")]
    Discontinued,
    #[error("it is not text")]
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
    pub fn read(bytes: &[u8]) -> Result<Self, ObjectError> {
        let mut zip = ZipArchive::new(Cursor::new(bytes))?;
        let text = String::from_utf8(unpack(&mut zip, TEXT)?).map_err(|_| ObjectError::NotText)?;
        // The format is checked first, so a newer file is refused for its version rather
        // than for a field this version does not know.
        #[derive(Deserialize)]
        struct Format {
            format: u32,
        }
        let Format { format } = ron::from_str(&text)?;
        if format != FORMAT {
            return Err(ObjectError::Format(format));
        }
        let ObjectText { source, steps, .. } = ron::from_str(&text)?;
        let source = match source {
            SourceText::Mesh(name) => {
                let alone = |_: &str| Err(io::Error::other("a mesh in an object is one file"));
                let mesh = TriangleMesh::read_gltf(&unpack(&mut zip, &name)?, alone)?;
                SourceFile::Mesh(Arc::new(mesh))
            }
            SourceText::Blank { size } => SourceFile::Blank { size },
        };
        Ok(Self { steps, source })
    }

    pub fn write(&self) -> Result<Vec<u8>, ObjectError> {
        let source = match &self.source {
            SourceFile::Mesh(_) => SourceText::Mesh(MESH.into()),
            &SourceFile::Blank { size } => SourceText::Blank { size },
        };
        let text = ObjectText {
            format: FORMAT,
            source,
            steps: self.steps.clone(),
        };
        let config = ron::ser::PrettyConfig::new().escape_strings(false);
        // Only plain data, which RON always writes.
        let text = ron::ser::to_string_pretty(&text, config).expect("objects serialize");

        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file(TEXT, options)?;
        zip.write_all(text.as_bytes())?;
        if let SourceFile::Mesh(mesh) = &self.source {
            zip.start_file(MESH, options)?;
            mesh.write_glb(&mut zip)?;
        }
        Ok(zip.finish()?.into_inner())
    }
}

/// What the file `name` in `zip` holds.
fn unpack(zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<Vec<u8>, ObjectError> {
    let mut bytes = Vec::new();
    // The size a zip gives is not to be trusted.
    let file = zip.by_name(name)?;
    file.take(MOST_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MOST_BYTES {
        return Err(ObjectError::TooLarge(name.into()));
    }
    Ok(bytes)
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
            TriangleMesh::read_stl(&bytes)?
        } else if is("glb") || is("gltf") {
            let folder = path.parent().unwrap_or(Path::new(""));
            let read = |file: &str| read_beside(folder, file);
            TriangleMesh::read_gltf(&bytes, read)?
        } else if is("ron") {
            // Objects were once text with an OBJ in it, which would read as a mesh without
            // its steps.
            return Err(ObjectError::Discontinued);
        } else {
            let text = str::from_utf8(&bytes).map_err(|_| ObjectError::NotText)?;
            TriangleMesh::read_obj(text)?
        };
        Ok(Self::Mesh(Arc::new(mesh)))
    }

    /// What it is in the app.
    pub fn load(&self) -> Result<Source, ObjectError> {
        Ok(match self {
            Self::Mesh(mesh) => Source::Mesh(Box::new(shaded(mesh))),
            Self::Blank { size } => {
                Source::Blank(WorkBox::new(*size).ok_or(ObjectError::BoxSize(*size))?)
            }
        })
    }

    /// Its work box's size, if it has no mesh.
    pub fn box_size(&self) -> Option<f32> {
        match self {
            Self::Mesh(_) => None,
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
        ObjectFile {
            steps,
            source: triangle(),
        }
    }

    fn triangle() -> SourceFile {
        SourceFile::Mesh(Arc::new(TriangleMesh::read_obj(TRIANGLE).unwrap()))
    }

    /// The text of `object` as it is saved.
    fn text(object: &ObjectFile) -> String {
        let written = object.write().unwrap();
        let mut zip = ZipArchive::new(Cursor::new(&written[..])).unwrap();
        String::from_utf8(unpack(&mut zip, TEXT).unwrap()).unwrap()
    }

    /// An object file with `text`, and no mesh.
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
        values.script_mut().values.insert("amount".into(), 0.25);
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
            source: SourceFile::Blank { size: 3.5 },
        };
        assert_eq!(ObjectFile::read(&blank.write().unwrap()).unwrap(), blank);
    }

    #[test]
    fn scripts_are_written_line_by_line() {
        let text = text(&object(vec![step(None, "line one\nline two\n")]));
        assert!(text.contains("\nline two\n"), "{text}");
    }

    /// Other programs can read the mesh once it is unpacked.
    #[test]
    fn the_mesh_is_a_glb() {
        let written = object(Vec::new()).write().unwrap();
        let mut zip = ZipArchive::new(Cursor::new(&written[..])).unwrap();
        let glb = unpack(&mut zip, "mesh.glb").unwrap();
        let imported = SourceFile::import(Path::new("mesh.glb"), glb).unwrap();
        assert_eq!(imported, triangle());
    }

    #[test]
    fn an_object_whose_mesh_is_not_there_is_refused() {
        let file = of_text("(format: 1, source: Mesh(\"mesh.glb\"), steps: [])");
        assert!(matches!(ObjectFile::read(&file), Err(ObjectError::Zip(_))));
    }

    #[test]
    fn an_stl_is_imported_whatever_the_case_of_its_extension() {
        let mut stl = Vec::new();
        let mesh = TriangleMesh::read_obj(TRIANGLE).unwrap();
        mesh.write_stl(&mut stl).unwrap();
        for name in ["part.stl", "PART.STL"] {
            let source = SourceFile::import(Path::new(name), stl.clone()).unwrap();
            assert_eq!(source, triangle(), "{name}");
        }
    }

    /// One would otherwise be imported as the mesh in it, and its steps be lost.
    #[test]
    fn an_object_in_the_text_format_of_before_is_refused() {
        let old = format!("(format: 1, steps: [], mesh: Obj(\"{TRIANGLE}\"))");
        let path = Path::new("old.distill.ron");
        assert!(matches!(
            SourceFile::import(path, old.into()),
            Err(ObjectError::Discontinued)
        ));
    }

    #[test]
    fn defaults_are_left_out() {
        let text = text(&object(vec![step(None, "s")]));
        assert!(!text.contains("name"), "{text}");
        assert!(!text.contains("values"), "{text}");
        let file = of_text("(format: 1, source: Blank(size: 2.0), steps: [(script: \"s\")])");
        assert!(ObjectFile::read(&file).unwrap().steps[0].enabled);
    }

    #[test]
    fn a_newer_format_is_refused_for_its_version_not_its_fields() {
        let file = of_text("(format: 2, something_new: true)");
        assert!(matches!(
            ObjectFile::read(&file),
            Err(ObjectError::Format(2))
        ));
    }

    fn true_distances() -> StepFile {
        StepFile {
            name: None,
            enabled: true,
            kind: KindFile::BuiltIn(Operation::TrueDistances),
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
    fn a_work_box_without_a_size_is_refused() {
        assert!(matches!(
            SourceFile::Blank { size: 0.0 }.load(),
            Err(ObjectError::BoxSize(_))
        ));
    }

    #[test]
    fn what_is_not_an_object_is_refused() {
        assert!(matches!(
            ObjectFile::read(b"v 0 0 0"),
            Err(ObjectError::Zip(_))
        ));
        assert!(matches!(
            ObjectFile::read(&of_text("v 0 0 0")),
            Err(ObjectError::Ron(_))
        ));
    }

    #[test]
    fn the_mesh_becomes_a_bevy_mesh() {
        let source = triangle().load().unwrap();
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
        assert_eq!(imported.unwrap(), triangle());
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
                let bytes = std::fs::read(&path).unwrap();
                let object =
                    ObjectFile::read(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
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
