//! The object file: one RON text file holding a model's mesh, its pipeline's steps and the
//! source of every script they run, so it opens anywhere with nothing else. Strings are
//! written as they are, not escaped, so scripts and the mesh read line by line and diff
//! well.

use std::collections::BTreeMap;

use bevy::{mesh::Mesh, prelude::*};
use bevy_obj::{ObjSettings, mesh::load_obj_as_mesh};
use distill_bevy::{Pipeline, PipelineStep, ScriptSource};
use serde::{Deserialize, Serialize};

/// The extension of object files.
pub const OBJECT_EXTENSION: &str = "distill.ron";

/// The version of the format written. Files of another version are refused, not guessed at.
const FORMAT: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ObjectFile {
    pub format: u32,
    pub steps: Vec<StepFile>,
    /// Last, as it is by far the longest.
    pub mesh: MeshFile,
}

/// The source mesh, kept as it was read so saving writes it back unchanged.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum MeshFile {
    /// The text of an OBJ file.
    Obj(String),
}

/// A step of the pipeline, with its script's source.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct StepFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, f64>,
    /// Last, so a step's settings come before its long script.
    pub script: String,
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
    #[error("written in format {0}, but only format {FORMAT} can be read")]
    Format(u32),
    #[error("the mesh is not text")]
    NotText,
    #[error("the mesh cannot be read: {0}")]
    Mesh(#[from] bevy_obj::mesh::ObjError),
    #[error("a script has not loaded yet")]
    ScriptNotLoaded,
}

impl ObjectFile {
    pub fn new(mesh: MeshFile, steps: Vec<StepFile>) -> Self {
        Self {
            format: FORMAT,
            steps,
            mesh,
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
        if format != FORMAT {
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

impl MeshFile {
    /// The OBJ file in `bytes`.
    pub fn obj(bytes: Vec<u8>) -> Result<Self, ObjectError> {
        String::from_utf8(bytes)
            .map(Self::Obj)
            .map_err(|_| ObjectError::NotText)
    }

    pub fn to_mesh(&self) -> Result<Mesh, ObjectError> {
        match self {
            Self::Obj(text) => Ok(load_obj_as_mesh(text.as_bytes(), &ObjSettings::default())?),
        }
    }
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
            let source = sources
                .get(&step.script)
                .ok_or(ObjectError::ScriptNotLoaded)?;
            Ok(StepFile {
                name: step.name.clone(),
                enabled: step.enabled,
                values: step.values.iter().cloned().collect(),
                script: source.text.clone(),
            })
        })
        .collect()
}

/// A pipeline of `steps`, each with a new script asset of its own.
pub fn pipeline_of(steps: &[StepFile], sources: &mut Assets<ScriptSource>) -> Pipeline {
    Pipeline {
        steps: steps
            .iter()
            .map(|step| PipelineStep {
                script: sources.add(ScriptSource::new(step.script.clone())),
                name: step.name.clone(),
                values: step.values.clone().into_iter().collect(),
                enabled: step.enabled,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRIANGLE: &str = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";

    fn step(name: Option<&str>, script: &str) -> StepFile {
        StepFile {
            name: name.map(str::to_string),
            enabled: true,
            values: BTreeMap::new(),
            script: script.to_string(),
        }
    }

    fn object(steps: Vec<StepFile>) -> ObjectFile {
        ObjectFile::new(MeshFile::Obj(TRIANGLE.to_string()), steps)
    }

    #[test]
    fn an_object_reads_back_as_written() {
        let mut values = step(
            Some("grow"),
            "fn sdf(p: vec3<f32>, d: f32) -> f32 {\n    return d - amount;\n}\n",
        );
        values.values.insert("amount".into(), 0.25);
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
        let text = object(Vec::new()).write().replace("format: 1", "format: 2");
        assert!(matches!(
            ObjectFile::read(&text),
            Err(ObjectError::Format(2))
        ));
    }

    #[test]
    fn a_newer_format_is_refused_for_its_version_not_its_fields() {
        let text = "(format: 2, something_new: true)";
        assert!(matches!(
            ObjectFile::read(text),
            Err(ObjectError::Format(2))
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
        let mesh = MeshFile::Obj(TRIANGLE.to_string()).to_mesh().unwrap();
        assert_eq!(mesh.count_vertices(), 3);
    }

    #[test]
    fn a_mesh_that_is_not_text_is_refused() {
        assert!(matches!(
            MeshFile::obj(vec![0xff, 0xfe]),
            Err(ObjectError::NotText)
        ));
    }

    #[test]
    fn a_pipeline_round_trips_through_its_steps() {
        let mut sources = Assets::<ScriptSource>::default();
        let mut grow = step(Some("grow"), "a");
        grow.values.insert("amount".into(), 0.5);
        grow.enabled = false;
        let steps = vec![grow, step(None, "b")];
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
                object.mesh.to_mesh().unwrap();
                for step in &object.steps {
                    distill_gpu::Script::compile(&step.script)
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
        assert_ne!(pipeline.steps[0].script, pipeline.steps[1].script);
    }
}
