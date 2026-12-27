//! Tests meshes that are imported from files, run without a window.

use distill_core::TriangleMesh;

use crate::{asset, folder, measure};
use test_tag::tag;

/// A mesh gives the same model in every format.
#[tag(slow)]
#[test]
fn an_stl_makes_what_its_obj_does() {
    let obj = asset("models/cow.obj");
    let text = std::fs::read_to_string(&obj).unwrap();
    let stl = folder("import_stl").join("cow.stl");
    let file = std::fs::File::create(&stl).unwrap();
    let mesh = TriangleMesh::read_obj(&text).unwrap();
    mesh.write_stl(std::io::BufWriter::new(file)).unwrap();

    let asked = ["--volume".into(), "--shape".into()];
    let (obj, stl) = (measure(&obj, &asked), measure(&stl, &asked));
    assert!(obj.volume.unwrap() > 0.0);
    assert_eq!(stl, obj);
}
