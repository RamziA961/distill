//! Models with places that lie on no flat or round surface. Those must not be taken for faces.

use std::f32::consts::FRAC_1_SQRT_2;

use super::*;

/// A soft seam is a parabola, which no surface fits.
#[test]
fn a_soft_seam_is_left_over_and_the_rest_is_found() {
    let faces = faces(|p| {
        let (floor, wall) = (p.y + 8.0, p.x + 8.0);
        let k = 10.0;
        let h = (k - (floor - wall).abs()).max(0.0) / k;
        let seam = floor.min(wall) - 0.25 * h * h * k;
        seam.max(box_of(p, Vec3::splat(16.0)))
    });
    let left = faces.unrecognised();
    assert_eq!(left.len(), 1, "{left:?}");
    // It is a parabola from one side to the other, 16.2 long and 32 wide.
    assert!((500.0..525.0).contains(&left[0].area), "{left:?}");
    assert!(left[0].point.truncate().distance(glam::DVec2::splat(-5.5)) < 1.0);
    assert_eq!(left[0].cause, Cause::SoftSeam);
    assert_eq!(kinds(&faces), [8, 0, 0, 0, 0]);
    // Its triangles are all those without a face.
    let mut triangles = left[0].triangles.clone();
    triangles.sort_unstable();
    let without: Vec<u32> = (0..)
        .zip(faces.of_triangles())
        .filter_map(|(triangle, face)| face.is_none().then_some(triangle))
        .collect();
    assert_eq!(triangles, without);
}

#[test]
fn an_ellipsoid_has_no_faces() {
    let faces = faces(|p| {
        let scaled = p / Vec3::new(20.0, 12.0, 15.0);
        (scaled.length() - 1.0) * 12.0
    });
    assert!(faces.list().is_empty(), "{:?}", faces.list());
    let [place] = faces.unrecognised() else {
        panic!("one place: {:?}", faces.unrecognised())
    };
    assert_eq!(place.cause, Cause::FreeShape);
    let size = place.bounds.extent();
    assert!(size.distance(Vec3::new(40.0, 24.0, 30.0)) < 0.5, "{size}");
}

/// Its sides and the block meet at edges, so it is not a seam.
#[test]
fn an_oval_hole_is_a_free_shape() {
    let faces = faces(|p| {
        let hole = (Vec2::new(p.x / 9.0, p.z / 6.0).length() - 1.0) * 6.0;
        box_of(p, Vec3::new(18.0, 8.0, 14.0)).max(-hole)
    });
    let causes: Vec<Cause> = faces.unrecognised().iter().map(|at| at.cause).collect();
    assert_eq!(causes, [Cause::FreeShape]);
}

/// Where the sides of this block lie between the voxels, the mesh breaks the bevel into many bits.
#[test]
fn a_tiny_bevel_is_one_place_along_its_whole_edge() {
    let size = Vec3::new(17.7, 7.7, 14.0);
    let faces = faces(|p| {
        let cut = (p.x - size.x + p.y - size.y + 0.33) * FRAC_1_SQRT_2;
        box_of(p, size).max(cut)
    });
    let has_no_face = |triangle| faces.of_triangles()[triangle as usize].is_none();
    let bits = (faces.net).groups(|triangle| has_no_face(triangle).then_some(()));
    assert!(bits.len() > 20, "{} bits", bits.len());
    let [place] = faces.unrecognised() else {
        panic!("one place: {:?}", faces.unrecognised())
    };
    assert_eq!(place.cause, Cause::TooSmall);
    assert!(place.bounds.extent().z > 26.0, "{:?}", place.bounds);
}

/// The side is flat all around a bump of only a few triangles, which is easy to overlook.
#[test]
fn a_small_bump_on_a_flat_side_is_not_part_of_it() {
    for width in [1.0, 1.5, 2.0] {
        let faces = faces(|p| {
            let from = Vec2::new(p.x - 3.3, p.z + 2.1).length() / width;
            let bump = 0.4 * (1.0 - from * from).max(0.0).powi(2);
            box_of(p, Vec3::new(18.0, 8.0, 14.0)).max(-20.0 - p.y)
                - if p.y > 4.0 { bump } else { 0.0 }
        });
        let on_bump = (faces.unrecognised().iter())
            .any(|place| place.point.distance(DVec3::new(3.3, 8.2, -2.1)) < 2.0);
        assert!(on_bump, "a bump {width} wide: {:?}", faces.unrecognised());
    }
}
