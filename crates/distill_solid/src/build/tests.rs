//! Builds solids from models whose distance is given by a formula.

use std::f64::consts::TAU;

use distill_core::{Aabb, TriangleMesh};
use glam::{DVec3, EulerRot, Quat, Vec2, Vec3};

use super::*;
use crate::{
    formulas::{
        bevelled, block, box_of, built, cone, crossing_bores, cube, faces, faces_in, filleted_post,
        mesh, post_with_hole, radius,
    },
    net::Net,
    solid::{Curve, Edge},
};

/// The solid of a model. Every edge and corner of it has to lie on the surface of the model.
fn solid(distance: impl Fn(Vec3) -> f32 + Copy) -> Solid {
    let solid = built(distance).unwrap_or_else(|problems| panic!("{problems:?}"));
    for edge in &solid.edges {
        let [start, end] = edge.corners.map(|corner| solid.corners[corner]);
        assert!(
            edge.curve.at(0.0).distance(start) < 1e-4,
            "{edge:?}, not {start}"
        );
        assert!(
            edge.curve.at(1.0).distance(end) < 1e-4,
            "{edge:?}, not {end}"
        );
        for i in 0..=100 {
            let point = edge.curve.at(f64::from(i) / 100.0);
            let off = distance(point.as_vec3()).abs();
            assert!(off < 3e-3, "{off} off at {point}, on {edge:?}");
        }
    }
    assert_eq!(solid.hole(), None);
    solid
}

/// How many corners, edges and faces there are.
fn counts(solid: &Solid) -> [usize; 3] {
    [solid.corners.len(), solid.edges.len(), solid.faces.len()]
}

/// How many edges are lines, circles and splines.
fn curves(solid: &Solid) -> [usize; 3] {
    let count = |is: fn(&Curve) -> bool| solid.edges.iter().filter(|e| is(&e.curve)).count();
    [
        count(|curve| matches!(curve, Curve::Line { .. })),
        count(|curve| matches!(curve, Curve::Circle(_))),
        count(|curve| matches!(curve, Curve::Spline(_))),
    ]
}

#[test]
fn a_block_with_a_hole_has_lines_and_circles() {
    let solid = solid(block);
    // Each of the three circles has one corner, where it starts.
    assert_eq!(counts(&solid), [8 + 3, 12 + 3, 8]);
    assert_eq!(curves(&solid), [12, 3, 0]);
    let corner = DVec3::new(18.0, 8.0, 14.0);
    assert!(solid.corners.iter().any(|at| at.distance(corner) < 1e-6));
}

#[test]
fn it_does_not_matter_how_a_model_lies() {
    let turn = Quat::from_euler(EulerRot::XYZ, 0.4, 1.1, -0.3);
    let solid = solid(|p| block(turn * (p - Vec3::new(0.3, -0.2, 0.7))));
    assert_eq!(counts(&solid), [11, 15, 8]);
    assert_eq!(curves(&solid), [12, 3, 0]);
}

#[test]
fn a_fillet_goes_on_smoothly_into_its_neighbours() {
    let solid = solid(filleted_post);
    assert_eq!(curves(&solid), [12, 3, 0]);
}

#[test]
fn a_box_with_round_edges_has_three_arcs_around_each_corner() {
    let solid = solid(|p| box_of(p, Vec3::new(16.0, 12.0, 14.0)) - 4.0);
    assert_eq!(counts(&solid), [24, 48, 26]);
    assert_eq!(curves(&solid), [24, 24, 0]);
}

/// A whole ball or ring has no edge of its own, so it is cut in two.
#[test]
fn a_ball_and_a_ring_are_two_halves_each() {
    let ball = solid(|p| p.length() - 15.0);
    assert_eq!(counts(&ball), [1, 1, 2]);
    let ring = solid(|p| Vec2::new(radius(p) - 14.0, p.y).length() - 5.0);
    assert_eq!(counts(&ring), [2, 2, 2]);
}

#[test]
fn a_hole_that_comes_out_of_a_round_side_has_an_edge_of_its_own() {
    let solid = solid(post_with_hole);
    assert_eq!(counts(&solid), [4, 4, 4]);
    assert_eq!(curves(&solid), [0, 2, 2]);
}

/// Where the two edges cross, both surfaces face the same way, and do not say where the edges go.
#[test]
fn bores_of_the_same_radius_cross_in_two_points() {
    let solid = solid(|p| crossing_bores(6.0, 6.0, p));
    for top in [6.0, -6.0] {
        let crossing = DVec3::new(0.0, top, 0.0);
        let found = solid
            .corners
            .iter()
            .filter(|at| at.distance(crossing) < 1e-4);
        assert_eq!(found.count(), 1, "{:?}", solid.corners);
    }
    assert_eq!(counts(&solid), [8 + 4 + 2, 12 + 4 + 4, 6 + 4]);
}

#[test]
fn parts_that_do_not_touch_are_all_built() {
    let solid = solid(|p| {
        let one = box_of(p - Vec3::new(-10.0, 0.0, 0.0), Vec3::splat(6.0));
        one.min((p - Vec3::new(10.0, 0.0, 0.0)).length() - 7.0)
    });
    assert_eq!(counts(&solid), [8 + 1, 12 + 1, 6 + 2]);
}

#[test]
fn narrow_bevels_meet_at_corners() {
    let solid = solid(|p| {
        let q = Vec2::new(p.x, p.z).abs() - Vec2::new(20.0, 14.0) + 6.0;
        let outline = q.max(Vec2::ZERO).length() + q.max_element().min(0.0) - 6.0;
        bevelled(outline, p.y.abs() - 5.0, 1.0)
    });
    // Around each end there are two rings of 8 corners.
    assert_eq!(counts(&solid), [32, 4 * 8 + 3 * 8, 26]);
}

#[test]
fn what_was_not_recognised_is_refused() {
    let egg = |p: Vec3| ((p / Vec3::new(20.0, 12.0, 15.0)).length() - 1.0) * 12.0;
    let problems = built(egg).unwrap_err();
    assert!(matches!(problems[..], [Problem::NotRecognised(_)]));
    assert!(problems[0].to_string().starts_with("The surface at ("));
}

#[test]
fn a_void_belongs_to_the_body_around_it() {
    let solid = solid(|p| {
        let hollow = box_of(p, Vec3::splat(18.0)).max(-box_of(p, Vec3::splat(13.0)));
        // A ball lies loose in the void, and has a void of its own.
        hollow.min((p.length() - 9.0).abs() - 2.0)
    });
    let mut bodies: Vec<[usize; 2]> = (solid.bodies.iter())
        .map(|body| [body.outside.len(), body.voids.iter().map(Vec::len).sum()])
        .collect();
    bodies.sort_unstable();
    assert_eq!(bodies, [[2, 2], [6, 6]]);
}

/// The mesh has no vertex where the edges cross, and connects two of the faces there.
#[test]
fn bores_of_the_same_radius_may_lie_anywhere() {
    let solid = solid(|p| {
        let q = p - Vec3::new(1.137, 0.713, -0.291);
        let bores = Vec2::new(q.y, q.z)
            .length()
            .min(Vec2::new(q.x, q.y).length())
            - 6.0;
        box_of(p, Vec3::new(18.0, 12.0, 16.0)).max(-bores)
    });
    assert_eq!(counts(&solid), [8 + 4 + 2, 12 + 4 + 4, 6 + 4]);
}

#[test]
fn a_bore_may_end_in_another_of_the_same_radius() {
    let solid = solid(|p| {
        let blind = (Vec2::new(p.x, p.y).length() - 6.0).max(-p.z);
        let bores = (Vec2::new(p.y, p.z).length() - 6.0).min(blind);
        box_of(p, Vec3::new(18.0, 12.0, 16.0)).max(-bores)
    });
    assert_eq!(counts(&solid), [8 + 3 + 2, 12 + 3 + 2, 6 + 2]);
}

/// The side of the post touches the side of the block along a line, which ends at the corner.
#[test]
fn a_post_may_be_flush_with_a_side() {
    let solid = solid(|p| {
        let plate = box_of(p + 8.0 * Vec3::Y, Vec3::new(18.0, 6.0, 16.0));
        let post = (radius(p - 8.0 * Vec3::X) - 10.0).max((p.y - 2.0).abs() - 10.0);
        plate.min(post)
    });
    let corner = DVec3::new(18.0, -2.0, 0.0);
    assert!(solid.corners.iter().any(|at| at.distance(corner) < 1e-5));
}

/// Three faces touch each other at each corner, and their surfaces hardly say where that is.
#[test]
fn rounds_of_different_sizes_meet() {
    let round = |a: f32, b: f32, r: f32| {
        let q = Vec2::new(a + r, b + r);
        q.max(Vec2::ZERO).length() + q.max_element().min(0.0) - r
    };
    let solid = solid(|p| {
        let q = p.abs() - Vec3::new(19.0, 11.0, 16.0);
        round(round(q.x, q.z, 8.0), q.y, 3.0)
    });
    // Around each corner of the block there is a piece of a ring, which has four sides.
    assert_eq!(counts(&solid), [32, 56, 26]);
    assert_eq!(curves(&solid), [24, 32, 0]);
    let is_at = |at: f64, places: &[f64]| places.iter().any(|x| (at.abs() - x).abs() < 1e-3);
    for at in &solid.corners {
        assert!(
            is_at(at.x, &[11.0, 16.0, 19.0]) && is_at(at.y, &[8.0, 11.0]),
            "{at}"
        );
    }
}

/// The narrower bore ends in the wider one, and their edges pass each other without crossing.
#[test]
fn bores_of_nearly_the_same_radius_do_not_cross() {
    let solid = solid(|p| crossing_bores(6.0, 6.02, p));
    assert_eq!(counts(&solid), [8 + 4 + 2, 12 + 4 + 2, 6 + 3]);
}

/// People write 0.866 for half the root of three, and two sizes that should be one can differ.
#[test]
fn bores_may_differ_by_a_rounding_error() {
    for more in [1e-4, 3e-4, 1e-3, 3e-3] {
        let solid = solid(|p| crossing_bores(6.0, 6.0 + more, p));
        assert!(solid.faces.len() == 9 || solid.faces.len() == 10, "{more}");
    }
    let leaning = solid(|p| {
        let one = Vec2::new(p.y, p.z).length() - 6.0;
        let other = Vec2::new(p.y, 0.866 * p.z - 0.5 * p.x).length() - 6.0;
        box_of(p, Vec3::new(18.0, 12.0, 20.0)).max(-one.min(other))
    });
    assert_eq!(leaning.faces.len(), 6 + 4);
}

#[test]
fn a_small_void_is_one_wherever_the_model_lies() {
    for far in [1.0, 4.0, 8.0] {
        let middle = far * Vec3::new(1000.0, -700.0, 1300.0);
        let distance = move |p: Vec3| {
            let p = p - middle;
            box_of(p, Vec3::splat(18.0)).max(2.5 - p.length())
        };
        let bounds = Aabb::new(middle - 20.0, middle + 20.0);
        let solid = build(faces_in(bounds, distance)).unwrap();
        let [body] = &solid.bodies[..] else {
            panic!("{:?}", solid.bodies)
        };
        assert_eq!(body.voids.len(), 1);
    }
}

#[test]
fn parts_that_touch_in_a_point_are_refused_there() {
    let problems = built(|p| {
        let block = box_of(p + 8.0 * Vec3::Y, Vec3::new(18.0, 6.0, 14.0));
        block.min((p - 6.0 * Vec3::Y).length() - 8.0)
    })
    .unwrap_err();
    // It rests on the block 2 below the origin.
    let place = DVec3::new(0.0, -2.0, 0.0);
    assert!(problems.iter().all(|problem| {
        matches!(problem, Problem::Edge(at) | Problem::Corner(at) if at.distance(place) < 2.0)
    }));
}

#[test]
fn an_empty_model_is_refused() {
    let problems = built(|_| 5.0).unwrap_err();
    assert!(matches!(problems[..], [Problem::Empty]));
}

#[test]
fn a_cone_knows_whether_its_tip_is_there() {
    let bore = |p: Vec3| Vec2::new(p.x, p.y + 5.0).length() - 2.0;
    let tips = |solid: Solid| {
        (0..solid.faces.len())
            .filter(|face| solid.tip(*face).is_some())
            .count()
    };
    assert_eq!(tips(solid(cone)), 1);
    assert_eq!(tips(solid(|p| cone(p).max(-bore(p)))), 1);
    assert_eq!(tips(solid(|p| cone(p).max(p.y - 6.0))), 0);
}

/// Three quarters of a cone are left here. Its border goes up to the tip and down again.
#[test]
fn a_tip_at_a_border_is_a_corner() {
    let mut solid = solid(cone);
    let face = (0..2).find(|face| solid.tip(*face).is_some()).unwrap();
    let tip = solid.tip(face).unwrap();
    let Curve::Circle(circle) = &mut solid.edges[0].curve else {
        panic!("the foot of a cone is round")
    };
    circle.angle *= 0.75;
    let [start, end] = [0.0, 1.0].map(|t| solid.edges[0].curve.at(t));
    for (from, to) in [(end, tip), (tip, start)] {
        solid.edges.push(Edge {
            corners: [0, 0],
            curve: Curve::Line { from, to },
        });
    }
    solid.faces[face].borders = vec![
        (0..3)
            .map(|edge| Stretch {
                edge,
                forwards: true,
            })
            .collect(),
    ];
    assert_eq!(solid.tip(face), None);
}

#[test]
fn four_sides_meet_in_a_tip() {
    for height in [18.0, 18.2, 18.35] {
        let solid = solid(|p| {
            let side = p.x.abs().max(p.z.abs());
            (0.894_427_2 * side + 0.447_213_6 * (p.y - height)).max(-p.y - 8.0)
        });
        assert_eq!(counts(&solid), [5, 8, 5]);
    }
}

/// Rounding makes the mesh of this box cut off its edges by a few thousandths of a voxel.
#[test]
fn a_sliver_along_an_edge_is_no_bevel() {
    let distance = |p: Vec3| box_of(p, Vec3::new(7.674_065, 10.518_032, 10.570_07));
    let solid = build(faces_in(cube(30.0), distance)).unwrap();
    assert_eq!(counts(&solid), [8, 12, 6]);
}

/// A mesh that is open, or has a triangle that faces the wrong way, does not say what is inside.
#[test]
fn a_mesh_without_a_clear_inside_is_refused() {
    for change in [
        |mesh: &mut TriangleMesh| mesh.triangles[7].swap(0, 1),
        |mesh: &mut TriangleMesh| {
            mesh.triangles.pop();
        },
    ] {
        let (mut mesh, voxel) = mesh(block);
        change(&mut mesh);
        let mut faces = faces(block);
        // The faces are those of the whole mesh, as only what is next to what is of interest here.
        faces.net = Net::new(mesh, voxel);
        let problems = build(faces).unwrap_err();
        assert!(matches!(problems[..], [Problem::Open(_)]));
    }
}

/// Two posts of nearly the same size, side by side. Their sides meet the ends at such a small angle
/// that no point is on all of them, and that is said about the corner.
#[test]
fn a_corner_that_is_on_none_of_its_faces_is_refused() {
    let distance = |p: Vec3| {
        let one = (radius(p) - 9.0).max(p.y.abs() - 12.0);
        let other = (radius(p - Vec3::new(3.9, 0.0, 0.0)) - 4.97).max(p.y.abs() - 14.0);
        one.min(other)
    };
    let problems = built(distance).unwrap_err();
    assert!(matches!(problems[0], Problem::Corner(_)), "{problems:?}");
}

/// How long the lines of an outline are together, and how far any of them is from the circle around
/// the foot of the cone, which has a radius of 11.
fn circle_of(outline: &[[DVec3; 2]]) -> [f64; 2] {
    let length = outline.iter().map(|[from, to]| from.distance(*to)).sum();
    let off = (outline.iter().flatten())
        .map(|at| {
            (at.with_y(0.0).length() - 11.0)
                .abs()
                .max((at.y + 10.0).abs())
        })
        .fold(0.0, f64::max);
    [length, off]
}

/// The cone has one edge, which is the circle around its foot. The mesh only has it roughly.
#[test]
fn the_outline_follows_the_edges() {
    let found = faces(cone);
    let voxel = found.net.voxel;
    let around = TAU * 11.0;
    let [length, off] = circle_of(&found.outline());
    assert!((length - around).abs() < 0.2 * around, "{length}");
    assert!(off < voxel, "{off}");

    let outline = build(found).unwrap().outline();
    let [length, off] = circle_of(&outline);
    assert!((length - around).abs() < 1e-2 * around, "{length}");
    assert!(off < 1e-3, "{off}");
    assert!((outline.iter()).all(|[from, to]| from.distance(*to) <= voxel));
}
