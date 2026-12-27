//! Between an object file and the app: importing a mesh to start one from, and what its mesh
//! and steps are in Bevy. The file itself is [`distill_core::object`]'s.

use std::{
    path::{Component, Path},
    sync::Arc,
};

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Mesh, PrimitiveTopology},
    prelude::*,
};
use distill_bevy::{Pipeline, PipelineStep, ScriptSource, StepKind};
use distill_core::{
    ReadMeshError, TriangleMesh, WorkBox, WorkBoxError,
    object::{KindFile, ObjectFileError, ScriptFile, SourceFile, StepFile},
};

use crate::files;

/// A [`SourceFile`] loaded.
#[derive(Debug)]
pub enum Source {
    Mesh(Box<Mesh>),
    Blank(WorkBox),
}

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
}

/// The mesh file called `path`, holding `bytes`: an STL or a glTF if named as one, or else
/// an OBJ. A glTF's other files are read from beside it.
pub fn import(path: &Path, bytes: Vec<u8>) -> Result<SourceFile, ObjectError> {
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
    Ok(SourceFile::Mesh(Arc::new(mesh)))
}

/// What `source` is in the app.
pub fn load(source: &SourceFile) -> Source {
    match source {
        SourceFile::Mesh(mesh) => Source::Mesh(Box::new(shaded(mesh))),
        SourceFile::Blank(work_box) => Source::Blank(*work_box),
    }
}

/// Writes the values objects once kept beside their scripts into them, over whatever they
/// give, so the steps do as they did. One the script has no parameter for goes.
pub fn write_old_values(steps: &mut [StepFile]) {
    for step in steps {
        let name = step.label().unwrap_or("a step").to_string();
        let Some(script) = step.script_mut() else {
            continue;
        };
        for (parameter, value) in std::mem::take(&mut script.old_values) {
            match distill_gpu::replace_value(&script.text, &parameter, value) {
                Ok(text) => script.text = text,
                Err(error) => {
                    warn!("The value {value} of {parameter} in {name} was dropped: {error}");
                }
            }
        }
    }
}

/// The step `file` describes, whose script, if it runs one, `source` gives the asset of.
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

/// A pipeline of `steps`, each with a new script asset of its own.
pub fn pipeline_of(steps: &[StepFile], sources: &mut Assets<ScriptSource>) -> Pipeline {
    Pipeline {
        steps: steps
            .iter()
            .map(|step| {
                step_of(step, |script| {
                    sources.add(ScriptSource::new(script.text.clone()))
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
            let source = import(Path::new(name), stl.clone()).unwrap();
            assert_eq!(source, triangle(), "{name}");
        }
    }

    /// One would otherwise be imported as the mesh in it, and its steps be lost.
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
        let import_part = || import(&folder.join("part.GLTF"), gltf.into());
        let imported = import_part();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(imported.unwrap(), triangle());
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
        let pipeline = pipeline_of(&steps, &mut sources);
        assert_eq!(steps_of(&pipeline, &sources).unwrap(), steps);
    }

    /// Values were once kept beside a script, over its own, formulas too.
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

        // Saved half-way through an edit.
        let broken = |a: &str| script(a, "1.0").replace("d - b", "d - ;");
        let mut old = step(None, &broken("0.5"));
        old.script_mut().unwrap().old_values = [("a".to_string(), 0.25)].into();
        let mut steps = vec![old];
        write_old_values(&mut steps);
        assert_eq!(steps, [step(None, &broken("0.25"))]);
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
                load(&object.source);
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
        let script = |step: usize| pipeline.steps[step].script().unwrap();
        assert_ne!(script(0), script(1));
    }
}
