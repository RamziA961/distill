//! Converts between an object file and the app. This includes importing a mesh to start an
//! object from, and loading an object's mesh and steps into Bevy. The file itself is handled by
//! [`distill_core::object`].

use std::{
    path::{Component, Path},
    sync::Arc,
};

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Mesh, PrimitiveTopology},
    prelude::*,
};
use distill_bevy::{Pipeline, PipelineStep, ScriptModules, ScriptSource, StepKind};
use distill_core::{
    LengthUnit, ModelUnit, ReadMeshError, TriangleMesh, WorkBox, WorkBoxError,
    object::{KindFile, ObjectFileError, ScriptFile, SourceFile, StepFile},
};

use crate::files;

/// A [`SourceFile`] that has been loaded.
#[derive(Debug)]
pub enum Source {
    Mesh(Box<Mesh>),
    Blank(WorkBox),
}

/// Why a file could not be opened as an object, imported or saved.
#[derive(Debug, thiserror::Error)]
pub enum ObjectError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    File(#[from] ObjectFileError),
    #[error("it is an object from an older version of distill, which can no longer be opened")]
    Discontinued,
    #[error("the mesh is not text")]
    NotText,
    #[error("the mesh cannot be read: {0}")]
    Mesh(#[from] ReadMeshError),
    #[error(transparent)]
    WorkBox(#[from] WorkBoxError),
    #[error("a script has not loaded yet")]
    ScriptNotLoaded,
    #[error("the modules have not loaded yet")]
    ModulesNotLoaded,
    /// No object can be shown, for this reason: see [`super::cannot_show`].
    #[error("{0}")]
    CannotShow(String),
}

/// Imports the mesh file named `path`, whose content is `bytes`. It is read as an STL or a glTF
/// if its name says so, and as an OBJ otherwise. If a glTF has other files, they are read from
/// the same folder. Also returns how long a model unit is, if the format says so.
pub fn import(path: &Path, bytes: Vec<u8>) -> Result<(SourceFile, Option<ModelUnit>), ObjectError> {
    let is = |extension: &str| {
        let named = path.extension();
        named.is_some_and(|named| named.eq_ignore_ascii_case(extension))
    };
    let mut unit = None;
    let mesh = if is("stl") {
        TriangleMesh::read_stl(&bytes)?
    } else if is("glb") || is("gltf") {
        let folder = path.parent().unwrap_or(Path::new(""));
        let read = |file: &str| read_beside(folder, file);
        // A glTF is always in metres.
        unit = ModelUnit::new(1.0, LengthUnit::Metres).ok();
        TriangleMesh::read_gltf(&bytes, read)?
    } else if is("ron") {
        // Object files used to be text that contained an OBJ. This would be read as a mesh,
        // without the steps.
        return Err(ObjectError::Discontinued);
    } else {
        let text = str::from_utf8(&bytes).map_err(|_| ObjectError::NotText)?;
        TriangleMesh::read_obj(text)?
    };
    Ok((SourceFile::Mesh(Arc::new(mesh)), unit))
}

/// Loads `source` for use in the app.
pub fn load(source: &SourceFile) -> Source {
    match source {
        SourceFile::Mesh(mesh) => Source::Mesh(Box::new(shaded(mesh))),
        SourceFile::Blank(work_box) => Source::Blank(*work_box),
    }
}

/// Objects used to store values separately from their scripts. This writes such values into the
/// scripts, in place of what is there, so that the steps still do the same. If a script has no
/// parameter for a value, the value is dropped.
pub fn write_old_values(steps: &mut [StepFile]) {
    for step in steps {
        let name = step.label().unwrap_or("a step").to_string();
        let Some(script) = step.script_mut() else {
            continue;
        };
        for (parameter, value) in std::mem::take(&mut script.old_values) {
            match distill_script::replace_value(&script.text, &parameter, value) {
                Ok(text) => script.text = text,
                Err(error) => {
                    warn!("The value {value} of {parameter} in {name} was dropped: {error}");
                }
            }
        }
    }
}

/// The step that `file` describes. If it runs a script, `source` returns the asset for it.
pub fn step_of(
    file: &StepFile,
    source: impl FnOnce(&ScriptFile) -> Handle<ScriptSource>,
) -> PipelineStep {
    PipelineStep {
        name: file.name.clone(),
        enabled: file.enabled,
        kind: match &file.kind {
            KindFile::Script(script) => StepKind::Script(source(script)),
            KindFile::BuiltIn(built_in) => StepKind::BuiltIn(built_in.clone()),
        },
    }
}

/// Reads a file that a mesh in `folder` refers to as `file`. The mesh could come from anyone, so
/// this only reads plain files in the folder or in folders inside it. It does not read devices
/// or paths to other machines.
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

/// The angle between two triangles, in radians, above which the edge that they share is drawn as
/// a sharp edge.
const SHARPEST: f32 = std::f32::consts::FRAC_PI_3;

/// `mesh` in the form in which Bevy draws it. Each triangle has its own corners, so that edges
/// can be shaded as sharp or smooth.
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

/// The steps of `pipeline` as they are written in a file, or an error if a script has not
/// loaded.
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
                    let source = sources.get(script);
                    KindFile::Script(ScriptFile {
                        text: source.ok_or(ObjectError::ScriptNotLoaded)?.text.clone(),
                        ..default()
                    })
                }
                StepKind::BuiltIn(built_in) => KindFile::BuiltIn(built_in.clone()),
            };
            Ok(StepFile {
                name: step.name.clone(),
                enabled: step.enabled,
                kind,
            })
        })
        .collect()
}

/// A pipeline with `steps`, each with a new script asset of its own, which can import from `modules`.
pub fn pipeline_of(
    steps: &[StepFile],
    modules: &Handle<ScriptModules>,
    sources: &mut Assets<ScriptSource>,
) -> Pipeline {
    Pipeline {
        steps: steps
            .iter()
            .map(|step| {
                step_of(step, |script| {
                    let source = ScriptSource::new(script.text.clone());
                    sources.add(source.with_modules(modules.clone()))
                })
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use distill_core::object::{BuiltIn, ObjectFile, Operation};

    use super::*;

    const TRIANGLE: &str = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";

    fn step(name: Option<&str>, script: &str) -> StepFile {
        StepFile::of_script(name, script)
    }

    fn triangle() -> SourceFile {
        SourceFile::Mesh(Arc::new(TriangleMesh::read_obj(TRIANGLE).unwrap()))
    }

    fn true_distances() -> StepFile {
        StepFile {
            name: None,
            enabled: true,
            kind: KindFile::BuiltIn(BuiltIn::new(Operation::TrueDistances)),
        }
    }

    #[test]
    fn an_stl_is_imported_whatever_the_case_of_its_extension() {
        let mut stl = Vec::new();
        let mesh = TriangleMesh::read_obj(TRIANGLE).unwrap();
        mesh.write_stl(&mut stl).unwrap();
        for name in ["part.stl", "PART.STL"] {
            let (source, _) = import(Path::new(name), stl.clone()).unwrap();
            assert_eq!(source, triangle(), "{name}");
        }
    }

    /// Otherwise, such a file would be imported as the mesh in it, and its steps would be lost.
    #[test]
    fn an_object_in_the_text_format_of_before_is_refused() {
        let old = format!("(format: 1, steps: [], mesh: Obj(\"{TRIANGLE}\"))");
        let path = Path::new("old.distill.ron");
        assert!(matches!(
            import(path, old.into()),
            Err(ObjectError::Discontinued)
        ));
    }

    #[test]
    fn the_mesh_becomes_a_bevy_mesh() {
        let source = load(&triangle());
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

    /// A `.gltf` file stores its positions in a separate file next to it.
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
        let import_part = || import(&folder.join("part.GLTF"), gltf.into());
        let imported = import_part();
        std::fs::remove_dir_all(&folder).unwrap();
        let metre = ModelUnit::new(1.0, LengthUnit::Metres).unwrap();
        assert_eq!(imported.unwrap(), (triangle(), Some(metre)));
        assert!(matches!(
            import_part(),
            Err(ObjectError::Mesh(ReadMeshError::File { .. }))
        ));
    }

    #[test]
    fn a_mesh_that_is_not_text_is_refused() {
        assert!(matches!(
            import(Path::new("part.obj"), vec![0xff, 0xfe]),
            Err(ObjectError::NotText)
        ));
    }

    #[test]
    fn a_pipeline_round_trips_through_its_steps() {
        let mut sources = Assets::<ScriptSource>::default();
        let mut grow = step(Some("grow"), "a");
        grow.enabled = false;
        let steps = vec![grow, true_distances(), step(None, "b")];
        let pipeline = pipeline_of(&steps, &Handle::default(), &mut sources);
        assert_eq!(steps_of(&pipeline, &sources).unwrap(), steps);
    }

    /// Values used to be stored separately from a script. They took the place of its own values,
    /// and even of formulas.
    #[test]
    fn values_kept_beside_a_script_are_written_into_it() {
        let sdf = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - b; }";
        let script = |a: &str, b: &str| {
            format!("override a: f32 = {a}; // How.\noverride b: f32 = {b};\n{sdf}")
        };
        let mut old = step(Some("grow"), &script("0.5", "a * 2.0"));
        old.script_mut().unwrap().old_values = [("a", 0.25), ("b", 3.0), ("gone", 1.0)]
            .map(|(n, v)| (n.into(), v))
            .into();
        let mut steps = vec![old, true_distances()];
        write_old_values(&mut steps);
        let now = step(Some("grow"), &script("0.25", "3.0"));
        assert_eq!(steps, [now, true_distances()]);

        // This was saved halfway through an edit.
        let broken = |a: &str| script(a, "1.0").replace("d - b", "d - ;");
        let mut old = step(None, &broken("0.5"));
        old.script_mut().unwrap().old_values = [("a".to_string(), 0.25)].into();
        let mut steps = vec![old];
        write_old_values(&mut steps);
        assert_eq!(steps, [step(None, &broken("0.25"))]);
    }

    /// The example and benchmark objects must still open when the format or the library for
    /// scripts changes.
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
                load(&object.source);
                let modules = distill_script::Modules::compile(&object.pipeline.modules);
                for script in object.pipeline.steps.iter().filter_map(StepFile::script) {
                    distill_script::Script::compile_with(&script.text, &modules)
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
        let pipeline = pipeline_of(
            &[step(None, "same"), step(None, "same")],
            &Handle::default(),
            &mut sources,
        );
        let script = |step: usize| pipeline.steps[step].script().unwrap();
        assert_ne!(script(0), script(1));
    }
}
