//! The benchmark. For each modelling task in `assets/benchmark/`, there is a reference pipeline.
//! It is run with `distill measure`, and the result is compared with what the task asks for. If
//! a test fails, a command, a library function or the field no longer does what the task needs.
//!
//! Positions on the surface must be right to within a voxel of the grid on which they were
//! measured, whose size `distill measure` reports.

use std::{f32::consts::PI, path::PathBuf};

use bevy::math::Vec3;
use distill_core::object::StepFile;
use distill_protocol::{Hit, Measurement};

use super::{asset, edit_steps, folder, measure};
use test_tag::tag;

/// The object of the benchmark `name`.
fn object(name: &str) -> PathBuf {
    asset(&format!("benchmark/{name}.distill"))
}

/// The object of the benchmark `name`, with its steps changed by `change`. This measures what
/// one part of a pipeline does, by changing only that part.
fn changed(name: &str, change: impl FnOnce(&mut [StepFile])) -> PathBuf {
    let edited = folder(&format!("benchmark_{name}")).join(format!("{name}.distill"));
    edit_steps(&object(name), &edited, change);
    edited
}

/// Sets the parameter `name` in the only step of `steps` whose script has it.
fn set(steps: &mut [StepFile], name: &str, value: f64) {
    let declared = format!("override {name}: f32");
    let mut scripts = (steps.iter_mut())
        .filter_map(StepFile::script_mut)
        .filter(|script| script.text.contains(&declared));
    let script = scripts.next().expect("a step has the parameter");
    script.text =
        distill_script::set_value(&script.text, &Default::default(), None, name, value).unwrap();
    assert!(scripts.next().is_none(), "two steps have {name}");
}

/// A point or a direction in the form that `distill measure` reads.
fn vector([x, y, z]: [f32; 3]) -> String {
    format!("{x},{y},{z}")
}

/// The flags that ask for the box and the volume of the solid.
fn box_and_volume() -> Vec<String> {
    ["--extent", "all", "--volume"].map(String::from).to_vec()
}

/// The flags that ask where a ray crosses the surface.
fn ray(origin: [f32; 3], direction: [f32; 3]) -> Vec<String> {
    vec!["--ray".into(), vector(origin), vector(direction)]
}

/// A ray that goes straight down from `(x, from, z)`.
fn down(x: f32, z: f32, from: f32) -> Vec<String> {
    ray([x, from, z], [0.0, -1.0, 0.0])
}

/// The first place where a ray meets the solid.
fn first(hits: &[Hit]) -> &Hit {
    let hit = hits.first().expect("the ray misses");
    assert!(hit.entering);
    hit
}

/// The difference between `actual` and `expected`, as a fraction of `expected`.
fn off_by(actual: f32, expected: f32) -> f32 {
    (actual - expected).abs() / expected
}

/// The box around the solid, from `--extent all`, as its lowest and its highest corner.
fn extent(measurement: &Measurement) -> ([f32; 3], [f32; 3]) {
    let bounds = measurement.extents[0].as_ref().expect("no solid");
    (bounds.min, bounds.max)
}

/// The largest difference between the corners of two boxes.
fn moved(a: ([f32; 3], [f32; 3]), b: ([f32; 3], [f32; 3])) -> f32 {
    (0..3)
        .flat_map(|i| [(a.0[i] - b.0[i]).abs(), (a.1[i] - b.1[i]).abs()])
        .fold(0.0, f32::max)
}

/// The task is to hollow a mesh for printing, with a given wall thickness. Here, this is the
/// bunny, in metres, with a wall of 4 mm. Its outside must stay where it was. A ray that goes in
/// along the surface's normal must cross that much wall before it reaches the cavity, which is
/// how the thickness gauge measures it.
#[tag(slow)]
#[test]
fn hollowing_leaves_a_wall_of_the_thickness_asked_for() {
    let thickness = 0.004;
    let hollow = object("hollow");
    let solid = changed("hollow", |steps| steps[0].enabled = false);
    let source = measure(&solid, &box_and_volume());
    let (min, max) = extent(&source);

    // Use rays straight down over the bunny to find points on top of it, and the direction in
    // which the surface faces there.
    let steps = 10;
    let rays = (0..steps * steps).flat_map(|i| {
        let along =
            |n, axis: usize| min[axis] + (max[axis] - min[axis]) * (n as f32 + 0.5) / steps as f32;
        down(along(i % steps, 0), along(i / steps, 2), max[1] + 0.01)
    });
    let looked = measure(
        &hollow,
        &box_and_volume().into_iter().chain(rays).collect::<Vec<_>>(),
    );
    let voxel = looked.voxel_size.max(source.voxel_size);
    let outside_moved = moved(extent(&looked), extent(&source));
    assert!(outside_moved < voxel, "the outside moved {outside_moved}");
    let (before, after) = (source.volume.unwrap(), looked.volume.unwrap());
    eprintln!("hollow: volume {before} to {after}");
    assert!(after < 0.5 * before, "hollowing left {after} of {before}");
    let surface: Vec<(Vec3, Vec3)> = looked
        .rays
        .iter()
        .filter(|hits| !hits.is_empty())
        .map(|hits| {
            let hit = first(hits);
            (Vec3::from(hit.point), Vec3::from(hit.normal.unwrap()))
        })
        .collect();

    // Go in along each normal from just outside. The wall is between the first two crossings.
    let inward: Vec<String> = surface
        .iter()
        .flat_map(|&(p, n)| ray((p + 2.0 * voxel * n).to_array(), (-n).to_array()))
        .collect();
    let crossed = measure(&hollow, &inward);
    // Find where each ray leaves the wall, and the point a voxel further on. If that point is
    // inside the bunny before it was hollowed, the ray has reached the cavity. Otherwise, it
    // went through a part that is too thin to be hollow, such as an ear, and left the bunny.
    // Each also has the normal of the wall's far side, which points out of the solid.
    let leaving: Vec<(Vec3, Vec3, Vec3)> = crossed
        .rays
        .iter()
        .zip(&surface)
        .filter(|(hits, _)| hits.len() >= 2)
        .map(|(hits, &(_, n))| {
            let normal = Vec3::from(hits[1].normal.unwrap());
            (Vec3::from(hits[1].point), n, normal)
        })
        .collect();
    let past: Vec<String> = leaving
        .iter()
        .flat_map(|&(point, n, _)| ["--point".into(), vector((point - voxel * n).to_array())])
        .collect();
    let before_hollowing = measure(&solid, &past);
    let cavity: Vec<(Vec3, Vec3)> = leaving
        .iter()
        .zip(&before_hollowing.distances)
        .filter(|&(_, &d)| d < 0.0)
        .map(|(&(point, _, normal), _)| (point, normal))
        .collect();
    assert!(
        cavity.len() > 30,
        "only {} of {} rays in reach the cavity",
        cavity.len(),
        leaving.len()
    );

    // Now go back out from each place where a ray reached the cavity, against the cavity's
    // normal there. The inner surface of a shell is one wall thickness from the outside,
    // measured along its own normal, so this crosses the wall at a right angle. The ray inwards
    // may not. It follows the normal of the outside, and crosses the wall at an angle if the
    // closest point of the outside is in another direction.
    let found = measure(
        &hollow,
        &cavity
            .iter()
            .flat_map(|&(point, normal)| {
                ray(
                    (point + 2.0 * voxel * normal).to_array(),
                    (-normal).to_array(),
                )
            })
            .collect::<Vec<_>>(),
    );
    let to_cavity: Vec<f32> = found
        .rays
        .iter()
        .filter(|hits| hits.len() >= 2)
        .map(|hits| hits[1].distance - hits[0].distance)
        .collect();
    assert_eq!(to_cavity.len(), cavity.len(), "rays out from the cavity");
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

/// The task is to make a vase from a cylinder with a radius of 30 mm and a height of 100. It is
/// hollowed with a wall of 3 mm, and its top is cut off at 90. A ray down the middle must first
/// meet the floor, and a ray across must cross the wall twice. The volume must be that of a cup.
#[test]
fn a_vase_is_a_cylinder_hollowed_with_its_top_open() {
    let (radius, bottom, top, wall) = (30.0, -50.0, 40.0, 3.0);
    let mut asked = box_and_volume();
    asked.extend(down(0.0, 0.0, 60.0));
    asked.extend(ray([-40.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    let vase = measure(&object("vase"), &asked);
    let voxel = vase.voxel_size;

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

/// The task is to add a smooth fillet. A post with a radius of 10 mm stands on a plate, and is
/// joined to it with `op_smooth_union`, which reaches k = 6 mm.
///
/// In a section through the post, the fillet is the curve `√x + √y = √k`, measured from the
/// corner. At a distance of k / 4 from the post, it is therefore k / 4 above the plate, and it
/// meets the plate at a distance of k. The fillet adds a ring whose cross-section has an area of
/// k² / 6 and a centroid that is k / 5 from the post.
#[test]
fn a_fillet_is_the_shape_and_size_asked_for() {
    let (k, post, plate_top) = (6.0, 10.0, -20.0);
    let mut asked = box_and_volume();
    asked.extend(down(post + k / 4.0, 0.0, 40.0));
    asked.extend(down(post + k + 1.0, 0.0, 40.0));
    let filleted = measure(&object("fillet"), &asked);
    let sharp = measure(&changed("fillet", |steps| set(steps, "k", 0.001)), &asked);

    let voxel = filleted.voxel_size.max(sharp.voxel_size);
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

    // The plate is 80 by 10 by 80, and the post is 50 tall. Do not compare with the volume of
    // the sharp joint, because the ring would seem too large: the voxels of the grid lose a
    // little in the sharp crease.
    let ring = 2.0 * PI * (post + k / 5.0) * k * k / 6.0;
    let expected = 80.0 * 10.0 * 80.0 + PI * post * post * 50.0 + ring;
    let measured = filleted.volume.unwrap();
    eprintln!("fillet: volume {measured}, expected {expected} with a ring of {ring}");
    assert!(
        (measured - expected).abs() < 0.1 * ring,
        "the fillet holds {measured}"
    );
}

/// The task is to emboss a pattern on a surface. There are five by five studs with a radius of 3
/// mm, 12 mm apart, which rise 1.5 mm above a plate whose top is at 4. A ray down onto each stud
/// must meet its top, and rays between and outside the studs must meet the plate. Together, the
/// studs must add the volume of their cylinders.
#[test]
fn embossed_studs_stand_where_and_as_high_as_asked_for() {
    let (radius, height, spacing, plate_top) = (3.0, 1.5, 12.0, 4.0);
    let centres: Vec<(f32, f32)> = (-2..=2)
        .flat_map(|i| (-2..=2).map(move |j| (i as f32 * spacing, j as f32 * spacing)))
        .collect();
    let between = [(spacing / 2.0, spacing / 2.0), (3.0 * spacing, 0.0)];
    let mut asked = vec!["--volume".to_string()];
    asked.extend(
        centres
            .iter()
            .chain(&between)
            .flat_map(|&(x, z)| down(x, z, 20.0)),
    );

    let embossed = measure(&object("emboss"), &asked);
    let plain = measure(
        &changed("emboss", |steps| set(steps, "height", 0.0)),
        &asked,
    );
    let voxel = embossed.voxel_size.max(plain.voxel_size);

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
