//! Tests `distill mesh check`: what it prints, and how it fails.

use std::process::Output;

use super::{distill, folder};

/// Runs `distill mesh check` on a file with this name and text.
fn check(name: &str, text: &str) -> Output {
    let file = folder("mesh_check").join(name);
    std::fs::write(&file, text).unwrap();
    distill(["mesh".as_ref(), "check".as_ref(), file.as_os_str()])
}

/// A mesh with problems is not an error: the answer says what they are.
#[test]
fn the_problems_of_a_mesh_are_counted() {
    let output = check(
        "open.obj",
        "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 1 4 3\n",
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "{\"solid\":false,\"triangles\":3,\"parts\":1,\"open_edges\":3,\"crowded_edges\":0,\
         \"turned_edges\":0,\"crossings\":0,\"folds\":0,\"slivers\":0}\n"
    );
}

#[test]
fn a_file_without_a_mesh_is_an_error() {
    let output = check("empty.obj", "v 0 0 0\n");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("it has no triangles"), "{stderr}");
    assert!(output.stdout.is_empty());
}
