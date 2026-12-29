//! Tests `distill export --sharp-edges`: that it uses the scripts and their values, and that it
//! says why an object cannot be exported like that.

use std::{ffi::OsStr, path::Path, process::Output};

use bevy::math::Vec3;
use distill_core::{TriangleMesh, object::StepFile};

use crate::{asset, blank::blank, distill, folder};

const BOX: &str = "import distill::sdf::{box, op_union};
    override half: f32 = 0.41;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return op_union(d, box(p, vec3<f32>(half))); }";
const SHIFT: &str = "import distill::script::sample_sdf;
    override by: f32 = 0.1;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return sample_sdf(p - vec3<f32>(by, 0.0, 0.0)); }";
const BLUR: &str = "import distill::script::blur;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return blur(p, 0.05); }";

/// Runs `distill export` on `file`, which writes `model.stl` into `out`.
fn export(file: &Path, out: &Path, extra: &[&str]) -> Output {
    let args = ["export", "--headless", "--name", "model"].map(OsStr::new);
    let args = args.into_iter().chain([file.as_os_str(), out.as_os_str()]);
    distill(args.chain(extra.iter().map(OsStr::new)))
}

/// The mesh that `file` is exported as.
fn exported(file: &Path, extra: &[&str]) -> TriangleMesh {
    let out = file.with_file_name("out");
    let output = export(file, &out, extra);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    TriangleMesh::read_stl(&std::fs::read(out.join("model.stl")).unwrap()).unwrap()
}

/// The standard mesh has no vertex at a corner of the box, and the one with sharp edges does.
#[test]
fn an_export_with_sharp_edges_has_the_corners_that_the_scripts_describe() {
    let steps = [("box", BOX), ("shift", SHIFT)];
    let steps = steps.map(|(name, script)| StepFile::of_script(Some(name), script));
    let file = blank("sharp-box", steps.into());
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

#[test]
fn a_step_that_prevents_sharp_edges_is_named() {
    let steps = [("box", BOX), ("soften", BLUR)];
    let steps = steps.map(|(name, script)| StepFile::of_script(Some(name), script));
    let blurred = blank("sharp-refused", steps.into());
    let cow = asset("objects/cow.distill");
    let out = folder("sharp-refused-out").join("out");
    for (file, why) in [(blurred, "step 2 (soften)"), (cow, "imported mesh")] {
        let output = export(&file, &out, &["--sharp-edges"]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains(why), "{stderr}");
        assert!(!out.exists());
    }
}
