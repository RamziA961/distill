//! Checks solids against models that are not quite the same.

use std::convert::Infallible;

use futures_lite::future::block_on;
use glam::{EulerRot, Quat, Vec2, Vec3};

use super::*;
use crate::{
    build,
    formulas::{
        Formula, block, box_of, built, compared, cone, cube, faces_in, mesh, plain_block, radius,
    },
    solid::Curve,
};

/// Builds the solid of a model and compares it with that.
fn checked(distance: impl Fn(Vec3) -> f32 + Copy) -> Result<Checked, Vec<Problem>> {
    compared(built(distance)?, distance)
}

/// Compares a plain block with another model.
fn instead_of_block(other: impl Fn(Vec3) -> f32) -> Result<Checked, Vec<Problem>> {
    compared(built(plain_block).unwrap(), other)
}

#[test]
fn a_solid_that_is_the_same_passes() {
    for model in [block, |p: Vec3| {
        Vec2::new(radius(p) - 14.0, p.y).length() - 5.0
    }] {
        checked(model).unwrap();
    }
}

/// A groove this narrow can lie between two rows of voxels, where the mesh does not see it.
#[test]
fn a_narrow_groove_in_a_flat_side_is_found() {
    let (_, voxel) = mesh(plain_block);
    for width in [0.2, 0.35, 0.6] {
        let with_groove = |p: Vec3| {
            plain_block(p).max(-box_of(
                p - 8.0 * Vec3::Y,
                Vec3::new(width * voxel, 1.0, 9.0),
            ))
        };
        assert!(instead_of_block(with_groove).is_err(), "{width}");
    }
}

/// None of these has a single voxel in it, so the mesh is that of a plain block.
#[test]
fn what_the_mesh_missed_is_found() {
    let (_, voxel) = mesh(plain_block);
    for thickness in [0.02, 0.3, 0.9] {
        let sheet = |p: Vec3| box_of(p, Vec3::new(15.0, 0.5 * thickness * voxel, 11.0));
        let slit = |p: Vec3| plain_block(p).max(-sheet(p));
        let plate = |p: Vec3| plain_block(p).min(sheet(p - 14.0 * Vec3::Y));
        for (name, problems) in [
            ("slit", instead_of_block(slit).unwrap_err()),
            ("plate", instead_of_block(plate).unwrap_err()),
        ] {
            let all_missing = problems.iter().all(|p| matches!(p, Problem::Missing(_)));
            assert!(all_missing, "{name} of {thickness}: {problems:?}");
        }
    }
    let pin = |p: Vec3| (Vec2::new(p.y, p.z).length() - 0.35).max(p.x.abs() - 12.0);
    let bore = |p: Vec3| plain_block(p).max(-pin(p));
    assert!(instead_of_block(bore).is_err());
}

/// The distance only tells about the nearest surface, so the sides of the block can hide these.
#[test]
fn a_void_close_to_a_face_is_found() {
    let solid = built(plain_block).unwrap();
    let voxel = solid.net.voxel as f32;
    let pieces = vec![Vec::new(); solid.faces.len()];
    let half = 0.15 * voxel;
    let under = Vec3::new(18.0, 8.0, 14.0) - 0.1 * voxel - half;
    for shift in [0.0, 0.3, 0.7] {
        let along = shift * voxel;
        for at in [
            Vec3::new(3.0 + along, under.y, 1.0),
            Vec3::new(under.x, under.y, 1.0 + along),
            under - Vec3::new(0.0, 0.0, 0.1 * along),
        ] {
            let void = |p: Vec3| box_of(p - at, Vec3::splat(half));
            let model = &mut Formula(|p| plain_block(p).max(-void(p)));
            let Ok(on_faces) = block_on(faces::wrong(&solid, &pieces, model));
            let Ok(missing) = block_on(missing::surfaces(&solid, &pieces, &cube(30.0), model));
            assert!(on_faces.len() + missing.len() > 0, "a void at {at}");
        }
    }
}

/// The faces are clear here, and only the middle of the block is not.
#[test]
fn a_model_that_is_unclear_inside_is_refused() {
    let unclear_inside = |p: Vec3| {
        if p.length() < 3.0 {
            f32::NAN
        } else {
            plain_block(p)
        }
    };
    let problems = instead_of_block(unclear_inside).err().unwrap();
    assert!(matches!(problems[..], [Problem::Unclear(at)] if at.length() < 3.0));
}

#[test]
fn a_model_without_clear_distances_is_refused() {
    let in_a_corner = |p: Vec3| {
        if p.min_element() > 5.0 {
            f32::NAN
        } else {
            plain_block(p)
        }
    };
    assert!(instead_of_block(|_| f32::NAN).is_err());
    assert!(instead_of_block(in_a_corner).is_err());
    assert!(instead_of_block(|_| 0.0).is_err());
}

#[test]
fn a_model_that_is_inside_out_is_refused() {
    assert!(instead_of_block(|p| -plain_block(p)).is_err());
}

#[test]
fn a_bevel_that_is_smaller_than_a_voxel_is_not_lost_without_a_word() {
    for width in [0.15, 0.25, 0.4] {
        let result = checked(|p| {
            let block = plain_block(p);
            // Cuts the edge where the top meets one side.
            block.max((p.x - 18.0 + p.y - 8.0 + width) * std::f32::consts::FRAC_1_SQRT_2)
        });
        // It can also be found, or be refused at once. It must not disappear.
        if let Ok(checked) = result {
            assert_eq!(checked.solid.faces.len(), 7, "a bevel of {width}");
        }
    }
}

/// The model is a little smaller than its solid. A field that changes slowly says even less than that.
#[test]
fn a_slow_field_does_not_hide_how_far_off_the_model_is() {
    let (_, voxel) = mesh(plain_block);
    for steepness in [1.0, 0.5, 0.1] {
        let smaller = |p: Vec3| steepness * (plain_block(p) + 0.02 * voxel);
        let problems = instead_of_block(smaller).unwrap_err();
        assert_eq!(problems.len(), 6, "one for each side");
        for problem in &problems {
            let Problem::Off { by, .. } = problem else {
                panic!("{problem}");
            };
            let by = by / f64::from(voxel);
            assert!((0.015..0.03).contains(&by), "{by} voxels");
        }
    }
}

/// Very small round corners look like other shapes to a mesh that is too rough for them.
#[test]
fn small_rounds_are_right_or_refused() {
    let (_, voxel) = mesh(block);
    let mut passed = 0;
    for voxels in [0.3, 0.6, 1.0, 1.5, 2.0, 3.0, 5.0] {
        let radius = voxels * voxel;
        let result = checked(|p| box_of(p, Vec3::new(18.0, 8.0, 14.0) - radius) - radius);
        if let Ok(checked) = result {
            assert_eq!(checked.solid.faces.len(), 26, "a radius of {voxels} voxels");
            passed += 1;
        }
    }
    assert!(passed > 0, "even large rounds are refused");
}

/// The side bulges, by less and less. A narrow strip of it is nearly round, and all of it nearly
/// flat, but it is neither.
#[test]
fn a_side_that_is_nearly_flat_does_not_pass_for_flat() {
    let (_, voxel) = mesh(block);
    for voxels in [3.0, 0.3, 0.1, 0.05] {
        let result = checked(|p| {
            let bulge = voxels * voxel * (0.2 * p.x).cos() * (0.25 * p.z).cos();
            plain_block(p).max(p.y - 6.0 - bulge)
        });
        assert!(result.is_err(), "a bulge of {voxels} voxels");
    }
}

#[test]
fn an_edge_in_the_wrong_place_is_found() {
    let mut solid = built(block).unwrap();
    for edge in &mut solid.edges {
        if let Curve::Circle(circle) = &mut edge.curve {
            circle.center.x += 0.5;
        }
    }
    assert!(compared(solid, block).is_err());
}

/// Something cuts the cone so close to its tip that it is unclear whether the tip is left.
#[test]
fn an_edge_beside_a_tip_is_found() {
    let solid = built(cone).unwrap();
    let face = (0..2).find(|face| solid.tip(*face).is_some()).unwrap();
    let tip = solid.tip(face).unwrap();
    let edge_at = |far: f64| [DVec3::new(far, 0.0, 0.0), DVec3::new(far, 0.0, 1.0)];
    for (voxels, expected) in [(0.1, Some(tip)), (1.0, None)] {
        let piece = edge_at(voxels * solid.net.voxel).map(|at| tip + at);
        assert_eq!(borders::crossing(&solid, face, &[piece]), expected);
    }
}

/// The circle around the hole is moved over the edge of the block.
#[test]
fn edges_that_cross_are_found() {
    let mut solid = built(block).unwrap();
    let top = (0..solid.faces.len())
        .find(|face| solid.faces[*face].borders.len() == 2 && solid.outer_border(*face).is_some())
        .unwrap();
    let crossing = |solid: &Solid| borders::crossing(solid, top, &borders::pieces(solid, top));
    assert_eq!(crossing(&solid), None);
    for edge in &mut solid.edges {
        if let Curve::Circle(circle) = &mut edge.curve {
            circle.center.x = 18.0;
        }
    }
    let at = crossing(&solid).unwrap();
    assert!((at.x - 18.0).abs() < 1.0, "{at}");
}

#[test]
fn a_face_without_one_of_its_borders_is_found() {
    let mut solid = built(block).unwrap();
    for face in &mut solid.faces {
        face.borders.truncate(1);
    }
    assert!(compared(solid, block).is_err());
}

/// Three faces that lean in different ways meet in corners where a step away from one of them goes
/// along or into another.
#[test]
fn corners_of_leaning_parts_pass() {
    let turn = Quat::from_euler(EulerRot::XYZ, 0.3, 0.6, -0.2);
    let other = |p: Vec3| {
        box_of(
            turn * (p - Vec3::new(2.0, 1.0, 1.0)),
            Vec3::new(5.0, 17.0, 4.0),
        )
    };
    checked(|p| plain_block(p).max(-other(p))).unwrap();
    checked(|p| plain_block(p).min(other(p))).unwrap();
}

/// A groove across a face is seen if it is as wide as this says, wherever it lies.
#[test]
fn a_groove_of_the_size_that_is_named_is_found() {
    let detail = checked(plain_block).unwrap().detail as f32;
    let (_, voxel) = mesh(plain_block);
    assert!((detail - 0.25 * voxel).abs() < 1e-6);
    for part in [0.0, 0.2, 0.4, 0.6, 0.8] {
        let at = Vec3::new(3.0 + part * detail, 8.0, 0.0);
        let groove = |p: Vec3| box_of(p - at, Vec3::new(0.5 * detail, 1.0, 20.0));
        assert!(instead_of_block(|p| plain_block(p).max(-groove(p))).is_err());
    }
}

/// How far a round post is from `p`. It stands along the y axis.
fn post(p: Vec3, r: f32, half: f32) -> f32 {
    (radius(p) - r).max(p.y.abs() - half)
}

/// A cone with its tip at the height `top`. Its side leans by `lean` radians.
fn leaning_cone(p: Vec3, lean: f32, top: f32, foot: f32) -> f32 {
    let (sin, cos) = lean.sin_cos();
    (radius(p) * cos + (p.y - top) * sin).max(-foot - p.y)
}

/// Checks the solid of a model that is too large for the other tests.
fn passes(distance: impl Fn(Vec3) -> f32 + Copy) {
    let solid = build(faces_in(cube(30.0), distance)).unwrap();
    compared(solid, distance).unwrap();
}

/// A few triangles where the bore leaves the post lie on one face, but are cut off from the rest of it.
#[test]
fn a_bore_may_leave_a_post_at_any_angle() {
    let turn = Quat::from_xyzw(0.420_185_8, 0.141_825_17, 0.227_059_48, 0.867_048_7);
    passes(|p| {
        let q = p - Vec3::new(-8.042_478, -3.570_652_5, 2.907_524);
        post(turn * p, 12.458_014, 9.350_187).max(-post(q, 5.167_086_6, 8.395_473_5))
    });
}

/// The mesh goes a little past a corner where the slot ends, and comes back.
#[test]
fn a_slot_may_cut_a_post_at_any_angle() {
    let turn = Quat::from_xyzw(0.022_599_075, 0.211_069_85, -0.221_848_4, 0.951_694_37);
    let turn_slot = Quat::from_xyzw(-0.056_397_41, -0.667_450_4, 0.189_781_17, 0.717_852_6);
    passes(|p| {
        let q = turn_slot * (p - Vec3::new(-8.525_15, 3.071_445_5, -2.567_240_7));
        let slot = box_of(q, Vec3::new(4.093_506_3, 5.663_563_7, 8.601_345));
        post(turn * p, 12.204_781, 11.126_619).max(-slot)
    });
}

/// The rim of this cone is thin and sharp, and the mesh has a tiny hole through it. The border around
/// that hole lies on the same circle as the rim, but is not all of it.
#[test]
fn a_hole_in_the_mesh_does_not_become_a_second_rim() {
    let turn = Quat::from_xyzw(-0.072_237_92, 0.485_532_43, 0.064_928_204, 0.868_806_2);
    let cone = |p: Vec3| leaning_cone(turn * p, 0.660_957_95, 11.026_232, 6.843_425_8);
    match build(faces_in(cube(30.0), cone)) {
        Ok(solid) => assert_eq!(solid.edges.len(), 1),
        Err(problems) => assert!(matches!(problems[..], [Problem::Edge(_)])),
    }
}

/// A point of the mesh beside the edge between the two can lie on the other face than its triangle.
#[test]
fn a_post_may_come_out_of_a_cone() {
    passes(|p| {
        let q = p - Vec3::new(-3.834_884_3, 3.245_333_7, -2.164_067_3);
        leaning_cone(p, 0.807_452_2, 12.206_209, 11.421_23).min(post(q, 5.087_548_3, 5.320_255))
    });
}

/// The ball meets the post at a small angle. Points of the mesh beside the edge land past it on the
/// post, where the model is the ball.
#[test]
fn a_ball_may_come_out_of_a_post() {
    let ball = |p: Vec3| (p - Vec3::new(9.0, 2.0, 0.0)).length() - 4.0;
    checked(|p| post(p, 9.0, 12.0).min(ball(p))).unwrap();
}

/// The side of the cone ends in a tip that is too thin for the model to have a clear direction.
#[test]
fn a_face_may_end_in_a_thin_tip() {
    passes(|p| {
        let q = p - Vec3::new(6.977_265_4, -4.446_681, 6.525_895);
        (p.length() - 5.616_037).min(leaning_cone(q, 0.680_060_4, 5.113_218_3, 9.464_317))
    });
}

/// Keeps every question that a model is asked.
struct Listening<F> {
    model: Formula<F>,
    questions: Vec<Vec<Vec3>>,
}

impl<F: Fn(Vec3) -> f32> Distances for Listening<F> {
    type Error = Infallible;
    async fn at(&mut self, points: &[Vec3]) -> Result<Vec<f32>, Infallible> {
        self.questions.push(points.to_vec());
        self.model.at(points).await
    }
}

/// Otherwise something between the points could be missed, or the check could not be cancelled.
#[test]
fn no_part_of_a_face_is_left_out() {
    let solid = built(plain_block).unwrap();
    let mut model = Listening {
        model: Formula(plain_block),
        questions: Vec::new(),
    };
    let pieces = vec![Vec::new(); solid.faces.len()];
    let Ok(wrong) = block_on(faces::wrong(&solid, &pieces, &mut model));
    assert!(wrong.is_empty());
    assert!(model.questions.len() > 1);
    assert!((model.questions.iter()).all(|points| points.len() < AT_ONCE + AT_ONCE / 10));
    let detail = DETAIL * solid.net.voxel;
    let mut asked = cells::Cells::new(detail);
    for point in model.questions.iter().flatten() {
        asked.add(point.as_dvec3(), *point);
    }
    for triangle in solid.net.mesh.iter_triangles() {
        for place in [triangle.centroid(), triangle.a.midpoint(triangle.b)] {
            let mut near = asked.near(place.as_dvec3());
            let is_near = |point: Vec3| f64::from(point.distance(place)) < detail;
            assert!(near.any(is_near), "nothing is asked near {place}");
        }
    }
}

/// The box leaves a tip of its side on the ring that is thinner than the triangles there, so only the
/// edges of that face reach into it.
#[test]
fn a_tip_may_reach_further_than_its_triangles() {
    let turn = Quat::from_xyzw(0.479_422_5, 0.081_477_39, 0.356_798_23, 0.797_628_16);
    passes(|p| {
        let box_at = p - Vec3::new(4.837_531, 7.563_268_7, 4.194_508_6);
        let size = Vec3::new(6.765_950_7, 6.033_194, 8.439_665);
        ring(turn * p, 12.357_828, 3.343_131_3).max(-box_of(box_at, size))
    });
}

/// The end of the post cuts a strip into the ring that is narrower than a voxel. The mesh has the
/// ring and the side of the post meet there instead.
#[test]
fn a_narrow_strip_along_an_edge_is_found() {
    let distance = |p: Vec3| {
        let q = p - Vec3::new(2.473_806_4, 8.742_434, 1.334_613_8);
        ring(p, 9.641_017, 2.256_406_8).max(-post(q, 5.317_081_5, 10.160_664))
    };
    let problems = compared(build(faces_in(cube(30.0), distance)).unwrap(), distance).unwrap_err();
    assert!(
        problems
            .iter()
            .all(|problem| matches!(problem, Problem::Missing(_)))
    );
}

fn ring(p: Vec3, r: f32, tube: f32) -> f32 {
    Vec2::new(radius(p) - r, p.y).length() - tube
}
