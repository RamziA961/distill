//! Tests objects without a mesh, run without a window.

use std::path::PathBuf;

use distill_core::{
    WorkBox,
    object::{ObjectFile, PipelineFile, SourceFile, StepFile},
};

use crate::{distill, folder, measure};

/// An object with `steps` and no mesh, in a box whose sides are 2 long. It is written to a
/// folder with the name `name`.
pub(super) fn blank(name: &str, steps: Vec<StepFile>) -> PathBuf {
    let file = folder(name).join("blank.distill");
    let source = SourceFile::Blank(WorkBox::default());
    let object = ObjectFile {
        pipeline: PipelineFile {
            steps,
            ..PipelineFile::default()
        },
        source,
        model_unit: None,
    };
    std::fs::write(&file, object.write().unwrap()).unwrap();
    file
}

#[test]
fn shapes_alone_make_an_object() {
    let ball = "import distill::sdf::{op_union, sphere};
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return op_union(d, sphere(p, 0.5)); }";
    let file = blank("blank-ball", vec![StepFile::of_script(None, ball)]);
    let volume = measure(&file, &["--volume".into()]).volume.unwrap();
    let expected = 4.0 / 3.0 * std::f32::consts::PI * 0.125;
    assert!((volume / expected - 1.0).abs() < 0.01, "{volume}");
}

/// If the object is empty, an export says so and writes nothing.
#[test]
fn an_empty_object_is_not_exported() {
    let file = blank("blank-empty", Vec::new());
    let out = file.with_file_name("out");
    let output = distill([
        "export".as_ref(),
        "--headless".as_ref(),
        file.as_os_str(),
        out.as_os_str(),
    ]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("The result is empty"), "{stderr}");
    assert!(!out.exists());
}
