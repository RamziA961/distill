//! Checks that every format of object files can still be read, and that none changes by accident.

use std::path::Path;

use distill_format::check;

use super::*;
use crate::object::PERCENT;

/// The newest format that a released version of distill saves objects in, or 0 before the first
/// release.
const RELEASED: u32 = 0;

const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/object/format");

#[test]
fn the_formats_are_as_described() {
    check::check(&descriptions(), RELEASED, Path::new(FOLDER));
}

/// Checks that the sample `name` of every format opens as `object`.
fn check_samples(name: &str, object: &ObjectFile) {
    let path = |number| format!("{FOLDER}/samples/v{number}-{name}.distill").into();
    for (path, bytes) in check::samples::<Newest>(RELEASED, path, || object.write().unwrap()) {
        assert_eq!(&ObjectFile::read(&bytes).unwrap(), object, "{path:?}");
    }
}

#[test]
fn a_saved_object_with_a_mesh_and_each_kind_of_step_opens() {
    let mesh = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 2 3 4\nf 3 1 4\n";
    let script = "// \"Quoted\", with a \\ in it.\noverride amount: f32 = 0.25;\n\n\
                  fn sdf(p: vec3<f32>, d: f32) -> f32 {\n    return d - amount;\n}\n";
    let sizes = "// The \"radius\".\noverride radius: f32 = 2.0;\n";
    let mut unnamed = StepFile::of_script(None, script);
    unnamed.enabled = false;
    let built_in = |operation| StepFile {
        name: None,
        enabled: true,
        kind: KindFile::BuiltIn(BuiltIn::new(operation)),
    };
    let mut crumbs = built_in(Operation::RemoveCrumbs);
    let KindFile::BuiltIn(settings) = &mut crumbs.kind else {
        unreachable!("it is built in");
    };
    settings.set(PERCENT, 5.0).unwrap();
    check_samples(
        "mesh",
        &ObjectFile {
            pipeline: PipelineFile {
                steps: vec![
                    StepFile::of_script(Some("grow"), script),
                    unnamed,
                    built_in(Operation::TrueDistances),
                    crumbs,
                ],
                modules: [("sizes".to_string(), sizes.to_string())].into(),
            },
            source: SourceFile::Mesh(Arc::new(TriangleMesh::read_obj(mesh).unwrap())),
            model_unit: Some(ModelUnit::new(40.0, LengthUnit::Millimetres).unwrap()),
        },
    );
}

#[test]
fn a_saved_object_without_a_mesh_opens() {
    check_samples(
        "blank",
        &ObjectFile {
            pipeline: PipelineFile::default(),
            source: SourceFile::Blank(WorkBox::new(3.5).unwrap()),
            model_unit: None,
        },
    );
}
