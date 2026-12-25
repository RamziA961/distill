//! Objects with no mesh, run without a window.

use std::path::PathBuf;

use crate::{distill, folder, measure, write_object};

/// An object in a box of 2 with `steps` and no mesh, written to a folder named `name`.
fn blank(name: &str, steps: &str) -> PathBuf {
    let file = folder(name).join("blank.distill");
    let text = format!("(format: 1, source: Blank(size: 2.0), steps: [{steps}])");
    write_object(&file, &text);
    file
}

#[test]
fn shapes_alone_make_an_object() {
    let ball = "(script: \"import distill::sdf::{op_union, sphere};
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return op_union(d, sphere(p, 0.5)); }\")";
    let file = blank("blank-ball", ball);
    let volume = measure(&file, &["--volume".into()]).volume.unwrap();
    let expected = 4.0 / 3.0 * std::f32::consts::PI * 0.125;
    assert!((volume / expected - 1.0).abs() < 0.01, "{volume}");
}

/// With nothing in it, an export says so and writes nothing.
#[test]
fn an_empty_object_is_not_exported() {
    let file = blank("blank-empty", "");
    let out = file.with_file_name("out");
    let output = distill([
        "export".as_ref(),
        "--headless".as_ref(),
        file.as_os_str(),
        out.as_os_str(),
    ]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("no solid"), "{stderr}");
    assert!(!out.exists());
}
