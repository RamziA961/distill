//! The benchmark: a reference pipeline for each modelling task in `assets/benchmark/`, run
//! with `distill measure`, its result measured against what the task asks for. A failure
//! says a command, a library function or the field no longer does what a task needs.
//!
//! The grid is 256 voxels a side, the mesh spanning 206 of them along its longest side, so
//! a voxel is that side / 206. Places on the surface are checked to within a voxel.

use std::{f32::consts::PI, path::PathBuf};

use bevy::math::Vec3;
use distill_protocol::{Hit, Measurement};
use serde_json::{Value, json};

use super::{asset, folder, has_gpu, measure};

/// Benchmark `name`'s object, with its text changed from `from` to `to` if given: the same
/// pipeline with one thing changed, to measure what that thing does.
fn object(name: &str, edit: Option<(&str, &str)>) -> PathBuf {
    let file = asset(&format!("benchmark/{name}.distill.ron"));
    let Some((from, to)) = edit else {
        return file;
    };
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(from), "{name} has no {from:?}");
    let edited = folder(&format!("benchmark_{name}")).join(format!("{name}.distill.ron"));
    std::fs::write(&edited, text.replacen(from, to, 1)).unwrap();
    edited
}

/// The width of a voxel on a grid around a mesh whose longest side is `longest`.
fn voxel(longest: f32) -> f32 {
    longest / 206.0
}

/// A ray from `origin` straight down.
fn down(x: f32, z: f32, from: f32) -> Value {
    json!({"origin": [x, from, z], "direction": [0.0, -1.0, 0.0]})
}

/// Where a ray first meets the solid.
fn first(hits: &[Hit]) -> &Hit {
    let hit = hits.first().expect("the ray misses");
    assert!(hit.entering);
    hit
}

/// How far `actual` is from `expected`, as a fraction of it.
fn off_by(actual: f32, expected: f32) -> f32 {
    (actual - expected).abs() / expected
}

/// The solid's box, as `[{}]` asks for it, as its lowest and highest corners.
fn extent(measurement: &Measurement) -> ([f32; 3], [f32; 3]) {
    let bounds = measurement.extents[0].as_ref().expect("no solid");
    (bounds.min, bounds.max)
}

/// The largest difference between two boxes' corners.
fn moved(a: ([f32; 3], [f32; 3]), b: ([f32; 3], [f32; 3])) -> f32 {
    (0..3)
        .flat_map(|i| [(a.0[i] - b.0[i]).abs(), (a.1[i] - b.1[i]).abs()])
        .fold(0.0, f32::max)
}

/// Hollow a mesh for printing, with a given wall thickness: the bunny, in metres, with a
/// 4 mm wall. Its outside stays where it was, and a ray in along the surface's normal,
/// found from the field's gradient, crosses that much wall before it reaches the cavity,
/// as the thickness gauge measures it.
#[test]
fn hollowing_leaves_a_wall_of_the_thickness_asked_for() {
    if !has_gpu() {
        return;
    }
    let thickness = 0.004;
    let hollow = object("hollow", None);
    let source = measure(
        &object("hollow", Some(("enabled: true", "enabled: false"))),
        &json!({"extents": [{}], "volume": true}),
    );
    let (min, max) = extent(&source);
    let voxel = voxel((0..3).map(|i| max[i] - min[i]).fold(0.0, f32::max));

    // Points on top of the bunny, from rays straight down over it.
    let steps = 20;
    let rays: Vec<Value> = (0..steps * steps)
        .map(|i| {
            let along = |n, axis: usize| {
                min[axis] + (max[axis] - min[axis]) * (n as f32 + 0.5) / steps as f32
            };
            down(along(i % steps, 0), along(i / steps, 2), max[1] + 0.01)
        })
        .collect();
    let looked = measure(
        &hollow,
        &json!({"extents": [{}], "volume": true, "rays": rays}),
    );
    let outside_moved = moved(extent(&looked), extent(&source));
    assert!(outside_moved < voxel, "the outside moved {outside_moved}");
    let (before, after) = (source.volume.unwrap(), looked.volume.unwrap());
    eprintln!("hollow: volume {before} to {after}");
    assert!(after < 0.5 * before, "hollowing left {after} of {before}");
    let surface: Vec<Vec3> = looked
        .rays
        .iter()
        .filter(|hits| !hits.is_empty())
        .map(|hits| Vec3::from(first(hits).point))
        .collect();

    // The normal at each: the field's gradient, from points a voxel either side on each
    // axis.
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    let points: Vec<[f32; 3]> = surface
        .iter()
        .flat_map(|&p| {
            axes.iter()
                .flat_map(move |&axis| [p + voxel * axis, p - voxel * axis])
        })
        .map(|p| p.to_array())
        .collect();
    let sampled = measure(&hollow, &json!({"points": points}));
    let normals: Vec<Vec3> = sampled
        .distances
        .chunks(6)
        .map(|d| Vec3::new(d[0] - d[1], d[2] - d[3], d[4] - d[5]).normalize())
        .collect();

    // In along each normal from just outside: the wall is between the first two crossings.
    let inward: Vec<Value> = surface
        .iter()
        .zip(&normals)
        .map(|(&p, &n)| json!({"origin": (p + 2.0 * voxel * n).to_array(), "direction": (-n).to_array()}))
        .collect();
    let crossed = measure(&hollow, &json!({"rays": inward}));
    // Where each ray leaves the wall, and a voxel further on: inside the bunny before it
    // was hollowed, the ray has reached the cavity. Elsewhere it went through a part too
    // thin to hollow, such as an ear, and left the bunny.
    let walls: Vec<(f32, Vec3)> = crossed
        .rays
        .iter()
        .zip(&normals)
        .filter(|(hits, _)| hits.len() >= 2)
        .map(|(hits, &n)| {
            let past = Vec3::from(hits[1].point) - voxel * n;
            (hits[1].distance - hits[0].distance, past)
        })
        .collect();
    let past: Vec<[f32; 3]> = walls.iter().map(|(_, past)| past.to_array()).collect();
    let solid = object("hollow", Some(("enabled: true", "enabled: false")));
    let before_hollowing = measure(&solid, &json!({"points": past}));
    let to_cavity: Vec<f32> = walls
        .iter()
        .zip(&before_hollowing.distances)
        .filter(|&(_, &d)| d < 0.0)
        .map(|(&(wall, _), _)| wall)
        .collect();
    assert!(
        to_cavity.len() > 100,
        "only {} of {} rays in reach the cavity",
        to_cavity.len(),
        walls.len()
    );
    let off: Vec<f32> = to_cavity
        .iter()
        .copied()
        .filter(|wall| (wall - thickness).abs() >= voxel)
        .collect();
    eprintln!(
        "hollow: {} of {} walls to the cavity are within a voxel of {thickness}; off: {off:?}",
        to_cavity.len() - off.len(),
        to_cavity.len()
    );
    assert!(off.is_empty(), "walls off by more than a voxel: {off:?}");
}

/// Make a vase from a cylinder: 30 mm in radius and 100 tall, hollowed with a 3 mm wall
/// and its top cut off at 90. A ray down its middle meets the floor first, and a ray
/// across it crosses the wall twice; its volume is a cup's.
#[test]
fn a_vase_is_a_cylinder_hollowed_with_its_top_open() {
    if !has_gpu() {
        return;
    }
    let (radius, bottom, top, wall) = (30.0, -50.0, 40.0, 3.0);
    let voxel = voxel(100.0);
    let across = json!({"origin": [-40.0, 0.0, 0.0], "direction": [1.0, 0.0, 0.0]});
    let vase = measure(
        &object("vase", None),
        &json!({"extents": [{}], "volume": true, "rays": [down(0.0, 0.0, 60.0), across]}),
    );

    let expected = ([-radius, bottom, -radius], [radius, top, radius]);
    let off = moved(extent(&vase), expected);
    assert!(
        off < voxel,
        "the vase is {:?}, not {expected:?}",
        extent(&vase)
    );

    let floor = first(&vase.rays[0]).point[1];
    assert!(
        (floor - (bottom + wall)).abs() < voxel,
        "a ray down the middle meets {floor}: the top is closed or the floor misplaced"
    );
    let crossings: Vec<f32> = vase.rays[1].iter().map(|hit| hit.point[0]).collect();
    let walls = [-radius, -radius + wall, radius - wall, radius];
    assert_eq!(crossings.len(), 4, "across the vase: {crossings:?}");
    for (crossing, wall) in crossings.iter().zip(walls) {
        assert!(
            (crossing - wall).abs() < voxel,
            "across the vase: {crossings:?}"
        );
    }

    let height = top - bottom;
    let inner = radius - wall;
    let volume = PI * (radius * radius * height - inner * inner * (height - wall));
    let measured = vase.volume.unwrap();
    eprintln!("vase: volume {measured}, expected {volume}");
    assert!(
        off_by(measured, volume) < 0.01,
        "the vase holds {measured} of material"
    );
}

/// Add a smooth fillet: a post of radius 10 mm on a plate, joined with `op_smooth_union`
/// reaching k = 6 mm. Seen in a section through the post, the fillet is the curve
/// `√x + √y = √k` from the corner, so it stands k / 4 above the plate k / 4 from the
/// post and meets the plate k from it. It adds a ring whose cross-section has area k² / 6,
/// its centroid k / 5 from the post.
#[test]
fn a_fillet_is_the_shape_and_size_asked_for() {
    if !has_gpu() {
        return;
    }
    let (k, post, plate_top) = (6.0, 10.0, -20.0);
    let voxel = voxel(80.0);
    let request = json!({
        "extents": [{}],
        "volume": true,
        "rays": [down(post + k / 4.0, 0.0, 40.0), down(post + k + 1.0, 0.0, 40.0)],
    });
    let filleted = measure(&object("fillet", None), &request);
    let sharp = measure(
        &object(
            "fillet",
            Some(("override k: f32 = 6.0;", "override k: f32 = 0.001;")),
        ),
        &request,
    );

    let off = moved(extent(&filleted), extent(&sharp));
    assert!(off < voxel, "the fillet moved the outside {off}");
    let quarter = first(&filleted.rays[0]).point[1];
    assert!(
        (quarter - (plate_top + k / 4.0)).abs() < voxel,
        "k / 4 from the post the fillet stands at {quarter}"
    );
    let beyond = first(&filleted.rays[1]).point[1];
    assert!(
        (beyond - plate_top).abs() < voxel,
        "past k from the post the plate is at {beyond}"
    );
    let sharp_corner = first(&sharp.rays[0]).point[1];
    assert!(
        (sharp_corner - plate_top).abs() < voxel,
        "a sharp joint has no fillet"
    );

    // The plate is 80 by 10 by 80, the post 50 tall. Against the sharp joint's volume the
    // ring would come out too large: the grid's voxels lose a little in the sharp crease.
    let ring = 2.0 * PI * (post + k / 5.0) * k * k / 6.0;
    let expected = 80.0 * 10.0 * 80.0 + PI * post * post * 50.0 + ring;
    let measured = filleted.volume.unwrap();
    eprintln!("fillet: volume {measured}, expected {expected} with a ring of {ring}");
    assert!(
        (measured - expected).abs() < 0.1 * ring,
        "the fillet holds {measured}"
    );
}

/// Emboss a pattern on a surface: five by five studs 3 mm in radius and 12 apart, standing
/// 1.5 mm above a plate whose top is at 4. A ray down onto each stud meets its top, rays
/// between and beyond them meet the plate, and they add their cylinders' volume.
#[test]
fn embossed_studs_stand_where_and_as_high_as_asked_for() {
    if !has_gpu() {
        return;
    }
    let (radius, height, spacing, plate_top) = (3.0, 1.5, 12.0, 4.0);
    let voxel = voxel(80.0);
    let centres: Vec<(f32, f32)> = (-2..=2)
        .flat_map(|i| (-2..=2).map(move |j| (i as f32 * spacing, j as f32 * spacing)))
        .collect();
    let mut rays: Vec<Value> = centres.iter().map(|&(x, z)| down(x, z, 20.0)).collect();
    let between = [(spacing / 2.0, spacing / 2.0), (3.0 * spacing, 0.0)];
    rays.extend(between.iter().map(|&(x, z)| down(x, z, 20.0)));
    let request = json!({"volume": true, "rays": rays});

    let embossed = measure(&object("emboss", None), &request);
    let plain = measure(
        &object(
            "emboss",
            Some(("override height: f32 = 1.5;", "override height: f32 = 0.0;")),
        ),
        &request,
    );

    for (hits, centre) in embossed.rays.iter().zip(&centres) {
        let y = first(hits).point[1];
        assert!(
            (y - (plate_top + height)).abs() < voxel,
            "the stud at {centre:?} stands at {y}"
        );
    }
    for (hits, at) in embossed.rays[centres.len()..].iter().zip(between) {
        let y = first(hits).point[1];
        assert!(
            (y - plate_top).abs() < voxel,
            "at {at:?} the plate is at {y}"
        );
    }

    let studs = centres.len() as f32 * PI * radius * radius * height;
    let added = embossed.volume.unwrap() - plain.volume.unwrap();
    eprintln!("emboss: added {added}, expected {studs}");
    assert!(off_by(added, studs) < 0.03, "the studs added {added}");
}
