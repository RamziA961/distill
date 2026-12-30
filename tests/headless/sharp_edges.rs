//! Tests `distill export --sharp-edges`: that it uses the scripts and their values, and that it
//! says why an object cannot be exported like that.

use std::path::Path;

use bevy::math::Vec3;
use distill_core::{
    TriangleMesh,
    object::{BuiltIn, KindFile, Operation, StepFile},
};

use crate::{asset, blank::blank, export::export_into, folder};

const BOX: &str = "import distill::sdf::{box, op_union};
    override half: f32 = 0.41;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return op_union(d, box(p, vec3<f32>(half))); }";
const SHIFT: &str = "import distill::script::sample_sdf;
    override by: f32 = 0.1;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return sample_sdf(p - vec3<f32>(by, 0.0, 0.0)); }";
const BLUR: &str = "import distill::script::blur;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return blur(p, 0.05); }";

const CUT: &str = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(d, p.x + p.y - 0.3); }";

/// A step that runs `script`.
fn step(name: &str, script: &str) -> StepFile {
    StepFile::of_script(Some(name), script)
}

/// The built-in step that makes distances true, named "true".
fn true_distances() -> StepFile {
    StepFile {
        kind: KindFile::BuiltIn(BuiltIn::new(Operation::TrueDistances)),
        ..step("true", "")
    }
}

/// The mesh that `file` is exported as.
fn exported(file: &Path, extra: &[&str]) -> TriangleMesh {
    let out = file.with_file_name("out");
    let output = export_into(file, &out, extra);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    TriangleMesh::read_stl(&std::fs::read(out.join("blank.stl")).unwrap()).unwrap()
}

/// The standard mesh has no vertex at a corner of the box, and the one with sharp edges does.
#[test]
fn an_export_with_sharp_edges_has_the_corners_that_the_scripts_describe() {
    let file = blank("sharp-box", vec![step("box", BOX), step("shift", SHIFT)]);
    let corner = Vec3::new(0.51, 0.41, 0.41);
    let missed = |extra: &[&str]| {
        let mesh = exported(&file, extra);
        let far = mesh.positions.iter().map(|p| p.distance(corner));
        far.fold(f32::INFINITY, f32::min)
    };
    let (standard, sharp) = (missed(&[]), missed(&["--sharp-edges"]));
    assert!(sharp < 1e-4, "{sharp}");
    assert!(standard > 10.0 * sharp.max(1e-4), "{standard} and {sharp}");
}

/// Blurring rounds the box, and rounds it alike in both meshes. The cut after it has a sharp edge
/// along the top of the box. A built-in step may come before the one that blurs, as its result is
/// stored.
#[test]
fn steps_after_one_that_reads_many_points_make_sharp_edges() {
    let steps = vec![
        step("box", BOX),
        true_distances(),
        step("soften", BLUR),
        step("cut", CUT),
    ];
    let file = blank("sharp-after-blur", steps);
    // Where the cut meets the top of the box, far from the corners, which are round.
    let edge = Vec3::new(-0.11, 0.41, 0.0);
    let missed = |extra: &[&str]| {
        let mesh = exported(&file, extra);
        let triangles = mesh.iter_triangles();
        let far = triangles.map(|t| t.closest_point(edge).distance(edge));
        far.fold(f32::INFINITY, f32::min)
    };
    let (standard, sharp) = (missed(&[]), missed(&["--sharp-edges"]));
    assert!(sharp < 1e-4, "{sharp}");
    assert!(standard > 5.0 * sharp.max(1e-4), "{standard} and {sharp}");
}

#[test]
fn a_step_that_prevents_sharp_edges_is_named() {
    let steps = vec![step("box", BOX), true_distances(), step("cut", CUT)];
    let built_in = blank("sharp-refused", steps);
    let cow = asset("objects/cow.distill");
    let out = folder("sharp-refused-out").join("out");
    for (file, why) in [(built_in, "step 2 (true)"), (cow, "imported mesh")] {
        let output = export_into(&file, &out, &["--sharp-edges"]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains(why), "{stderr}");
        assert!(!out.exists());
    }
}
