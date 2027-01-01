//! Models that have nothing but flat and round faces.

use super::*;

#[test]
fn a_block_with_a_hole_is_all_planes_a_cylinder_and_a_cone() {
    let faces = all_faces(block);
    assert_eq!(kinds(&faces), [6, 0, 1, 1, 0]);
    for face in faces.list() {
        assert!(face.off < 1e-3, "{face:?}");
        match face.surface {
            Surface::Cylinder(hole) => {
                assert_eq!(hole.radius, 6.0);
                assert_eq!((hole.axis.point.x, hole.axis.point.z), (4.0, -2.0));
                // The cylinder faces away from its axis, and the solid towards it.
                assert!(!face.faces_out);
            }
            Surface::Cone(bevel) => {
                assert!((bevel.angle.to_degrees() - 45.0).abs() < 1e-3, "{bevel:?}");
                assert!(bevel.radius > 0.0, "{bevel:?}");
            }
            Surface::Plane(side) => {
                let size = side.normal.abs().dot(DVec3::new(18.0, 8.0, 14.0));
                assert!((side.offset.abs() - size).abs() < 1e-6, "{side:?}");
                assert!(face.faces_out);
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn every_triangle_has_its_face() {
    let (mesh, _) = mesh(block);
    let faces = all_faces(block);
    for (triangle, face) in mesh.iter_triangles().zip(faces.of_triangles()) {
        let face = &faces.list()[face.unwrap() as usize];
        let off = face.surface.distance(triangle.centroid().as_dvec3());
        assert!(off.abs() < 0.1, "{face:?} is {off} from its triangle");
    }
    let all: f64 = faces.list().iter().map(|face| face.area).sum();
    let area: f32 = (mesh.iter_triangles())
        .map(|triangle| triangle.area_normal().length())
        .sum();
    assert!(
        (all / f64::from(area) - 1.0).abs() < 1e-3,
        "{all} of {area}"
    );
}

#[test]
fn a_round_fillet_is_a_torus() {
    let faces = all_faces(|p| {
        let plate = box_of(p + 10.0 * Vec3::Y, Vec3::new(20.0, 4.0, 20.0));
        let post = (radius(p) - 7.0).max(p.y - 12.0);
        filleted(plate, post, 3.0).max(-14.0 - p.y)
    });
    assert_eq!(kinds(&faces), [7, 0, 1, 0, 1]);
    let fillet = faces.list().iter().find_map(|face| match face.surface {
        Surface::Torus(torus) => Some(torus),
        _ => None,
    });
    let fillet = fillet.unwrap();
    assert!((fillet.ring - 10.0).abs() < 1e-3, "{fillet:?}");
    assert!((fillet.tube - 3.0).abs() < 1e-3, "{fillet:?}");
}

#[test]
fn a_whole_ball_and_a_whole_ring_are_one_face_each() {
    assert_eq!(kinds(&all_faces(|p| p.length() - 15.0)), [0, 1, 0, 0, 0]);
    let ring = |p: Vec3| Vec2::new(radius(p) - 14.0, p.y).length() - 5.0;
    assert_eq!(kinds(&all_faces(ring)), [0, 0, 0, 0, 1]);
}

/// Where two holes of the same radius cross, their edges meet at a point.
#[test]
fn equal_bores_that_cross_are_found() {
    let faces = all_faces(|p| {
        let bores = Vec2::new(p.y, p.z)
            .length()
            .min(Vec2::new(p.x, p.y).length())
            - 6.0;
        box_of(p, Vec3::new(18.0, 12.0, 16.0)).max(-bores)
    });
    let [planes, spheres, cylinders, cones, tori] = kinds(&faces);
    assert_eq!([planes, spheres, cones, tori], [6, 0, 0, 0]);
    assert!((2..=4).contains(&cylinders), "{cylinders}");
}

/// A post with flats around it, which leave only narrow strips of its bevel.
#[test]
fn narrow_faces_share_the_axis_of_larger_ones() {
    let faces = all_faces(|p| {
        let turn = p.z.atan2(p.x);
        let step = std::f32::consts::TAU / 9.0;
        let near = turn - step * (turn / step).round();
        let flats = radius(p) * near.cos() - 15.0;
        let outline = (radius(p) - 15.5).max(flats);
        bevelled(outline, p.y.abs() - 10.0, 0.8).max(5.0 - radius(p))
    });
    for face in faces.list() {
        if let Some(axis) = face.surface.axis() {
            let tilt = axis.direction.cross(DVec3::Y).length();
            assert!(tilt < 1e-6, "{face:?} is tilted by {tilt}");
        }
    }
}

/// A plate with round corners and a narrow bevel all around. The bevel is straight along the sides
/// and a part of a cone at each corner, and it goes from one to the other without an edge.
#[test]
fn a_narrow_bevel_that_turns_a_corner_is_found() {
    let faces = all_faces(|p| {
        let q = Vec2::new(p.x, p.z).abs() - Vec2::new(20.0, 14.0) + 6.0;
        let outline = q.max(Vec2::ZERO).length() + q.max_element().min(0.0) - 6.0;
        bevelled(outline, p.y.abs() - 5.0, 1.0)
    });
    assert_eq!(kinds(&faces), [6 + 8, 0, 4, 8, 0]);
}

#[test]
fn the_ends_of_two_posts_are_two_faces_on_one_plane() {
    let faces = all_faces(|p| {
        let plate = box_of(p + 10.0 * Vec3::Y, Vec3::new(20.0, 4.0, 10.0));
        let post = radius(Vec3::new(p.x.abs() - 12.0, p.y, p.z)) - 5.0;
        plate.min(post.max(p.y - 8.0).max(-12.0 - p.y))
    });
    let ends = faces.list().iter().filter(|face| {
        matches!(face.surface, Surface::Plane(plane) if (plane.offset.abs() - 8.0).abs() < 1e-6)
    });
    assert_eq!(ends.count(), 2);
    assert_eq!(kinds(&faces), [8, 0, 2, 0, 0]);
}

/// Each corner is a part of a ball with no edge around it. The smallest here has a radius of fewer
/// than four voxels.
#[test]
fn a_box_with_round_edges_has_round_corners() {
    for rounding in [2.0, 2.5, 3.0, 4.0, 9.0] {
        let half = Vec3::new(20.0, 16.0, 18.0);
        let faces = faces(|p| box_of(p, half - rounding) - rounding);
        assert_eq!(kinds(&faces), [6, 8, 12, 0, 0], "rounded by {rounding}");
        assert!(faces.unrecognised().is_empty(), "rounded by {rounding}");
    }
}

/// The flat end of a thin pin has so few samples that a huge ring would fit them too.
#[test]
fn the_ends_of_thin_pins_are_flat() {
    for size in [0.7, 0.9, 1.1] {
        let faces = faces(|p| {
            let plate = box_of(p + 10.0 * Vec3::Y, Vec3::new(20.0, 4.0, 10.0));
            let x = p.x - 7.0 * (p.x / 7.0).round().clamp(-2.0, 2.0);
            let pin = radius(Vec3::new(x, p.y, p.z)) - size;
            plate.min(pin.max(p.y - 4.0).max(-12.0 - p.y))
        });
        let [_, spheres, _, cones, tori] = kinds(&faces);
        assert_eq!([spheres, cones, tori], [0; 3], "pins of {size}");
    }
}

#[test]
fn narrow_faces_are_found_around_any_number_of_axes() {
    let faces = all_faces(|p| {
        let cell = |x: f32, last: f32| x - 8.0 * ((x / 8.0 - 0.5).round() + 0.5).clamp(-last, last);
        let p = Vec3::new(cell(p.x, 2.5), p.y, cell(p.z, 2.5));
        let post = bevelled(radius(p) - 3.0, p.y.abs() - 10.0, 0.8);
        post.max(1.5 - radius(p))
    });
    assert_eq!(kinds(&faces), [72, 0, 72, 72, 0]);
}
