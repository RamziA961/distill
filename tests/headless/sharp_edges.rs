//! Tests `distill export --sharp-edges`: that it uses the scripts and their values, and that it
//! says why an object cannot be exported like that.

use std::path::{Path, PathBuf};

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
const BARELY_BLURRED: &str = "import distill::script::blur;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return mix(d, blur(p, 0.05), 1e-6); }";

/// An object in the folder `folder`, whose steps have these names and scripts.
fn object(folder: &str, steps: [(&str, &str); 2]) -> PathBuf {
    let steps = steps.map(|(name, script)| StepFile::of_script(Some(name), script));
    blank(folder, steps.into())
}

/// The mesh that `file` is exported as.
fn exported(file: &Path, extra: &[&str]) -> TriangleMesh {
    let out = file.with_file_name("out");
    let output = export_into(file, &out, extra);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    TriangleMesh::read_stl(&std::fs::read(out.join("blank.stl")).unwrap()).unwrap()
}

/// How far `mesh` is from having a vertex at `corner`.
fn missed(mesh: &TriangleMesh, corner: Vec3) -> f32 {
    let far = mesh.positions.iter().map(|p| p.distance(corner));
    far.fold(f32::INFINITY, f32::min)
}

/// The standard mesh has no vertex at a corner of the box, and the one with sharp edges does.
#[test]
fn an_export_with_sharp_edges_has_the_corners_that_the_scripts_describe() {
    let file = object("sharp-box", [("box", BOX), ("shift", SHIFT)]);
    let missed = |extra: &[&str]| missed(&exported(&file, extra), Vec3::new(0.51, 0.41, 0.41));
    let (standard, sharp) = (missed(&[]), missed(&["--sharp-edges"]));
    assert!(sharp < 1e-4, "{sharp}");
    assert!(standard > 10.0 * sharp.max(1e-4), "{standard} and {sharp}");
}

/// A step that reads the model at many points gets the exact distance at each of them, so it rounds
/// off nothing that it does not mean to.
#[test]
fn a_step_that_reads_many_points_keeps_edges_sharp() {
    let file = object(
        "sharp-heavy",
        [("box", BOX), ("barely blurred", BARELY_BLURRED)],
    );
    let missed = missed(&exported(&file, &["--sharp-edges"]), Vec3::splat(0.41));
    assert!(missed < 1e-4, "{missed}");
}

#[test]
fn a_step_that_prevents_sharp_edges_is_named() {
    let steps = vec![
        StepFile::of_script(Some("box"), BOX),
        StepFile {
            name: Some("tidy".into()),
            enabled: true,
            kind: KindFile::BuiltIn(BuiltIn::new(Operation::RemoveCrumbs)),
        },
    ];
    let built_in = blank("sharp-refused", steps);
    let cow = asset("objects/cow.distill");
    let out = folder("sharp-refused-out").join("out");
    for (file, why) in [(built_in, "step 2 (tidy)"), (cow, "imported mesh")] {
        let output = export_into(&file, &out, &["--sharp-edges"]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains(why), "{stderr}");
        assert!(!out.exists());
    }
}
