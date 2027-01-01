//! Writes solids as STEP files and reads the entries again.

use std::collections::BTreeMap;

use glam::Vec3;

use super::*;
use crate::formulas::{block, box_of, built, compared, cone, post_with_hole};

/// The entries of the file of a model, by number.
fn entries(distance: impl Fn(Vec3) -> f32 + Copy) -> BTreeMap<usize, String> {
    let checked = compared(built(distance).unwrap(), distance);
    let file = write_step(&checked.unwrap(), "part");
    (file.lines().filter_map(|line| line.strip_prefix('#')))
        .map(|line| {
            let (id, entry) = line.split_once('=').unwrap();
            let entry = entry.strip_suffix(';').unwrap();
            (id.parse().unwrap(), entry.to_owned())
        })
        .collect()
}

/// The numbers of the entries that `entry` refers to.
fn refers_to(entry: &str) -> Vec<usize> {
    (entry.split('#').skip(1))
        .map(|other| {
            let digits: String = other.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().unwrap()
        })
        .collect()
}

/// An entry and all that it is made of.
fn all_of(entries: &BTreeMap<usize, String>, id: usize) -> Vec<&str> {
    let mut all = vec![entries[&id].as_str()];
    let mut next = 0;
    while next < all.len() {
        let others = refers_to(all[next]);
        all.extend(others.iter().map(|other| entries[other].as_str()));
        next += 1;
    }
    all
}

/// The faces on a surface of this `kind`, each with all that it is made of.
fn faces_on<'a>(entries: &'a BTreeMap<usize, String>, kind: &str) -> Vec<Vec<&'a str>> {
    (entries.iter())
        .filter(|(_, entry)| entry.starts_with("ADVANCED_FACE("))
        .map(|(id, _)| all_of(entries, *id))
        .filter(|all| all.iter().any(|entry| entry.starts_with(kind)))
        .collect()
}

fn count(entries: &BTreeMap<usize, String>, kind: &str) -> usize {
    let start = format!("{kind}(");
    entries
        .values()
        .filter(|entry| entry.starts_with(&start))
        .count()
}

#[test]
fn a_block_with_a_hole_has_all_its_entries() {
    let entries = entries(block);
    for (kind, expected) in [
        ("PLANE", 6),
        ("CYLINDRICAL_SURFACE", 1),
        ("CONICAL_SURFACE", 1),
        ("ADVANCED_FACE", 8),
        ("FACE_OUTER_BOUND", 6),
        ("EDGE_CURVE", 15),
        ("ORIENTED_EDGE", 30),
        ("VERTEX_POINT", 11),
        ("MANIFOLD_SOLID_BREP", 1),
    ] {
        assert_eq!(count(&entries, kind), expected, "{kind}");
    }
}

#[test]
fn entries_only_refer_to_earlier_ones() {
    for (id, entry) in entries(block) {
        for other in refers_to(&entry) {
            assert!(other < id, "#{id}={entry}");
        }
    }
}

#[test]
fn a_hollow_body_has_a_void() {
    let entries = entries(|p| box_of(p, Vec3::splat(18.0)).max(-box_of(p, Vec3::splat(13.0))));
    assert_eq!(count(&entries, "BREP_WITH_VOIDS"), 1);
    assert_eq!(count(&entries, "CLOSED_SHELL"), 2);
}

/// A border around a cone does not say which side of it the tip is on.
#[test]
fn the_tip_of_a_cone_is_a_border() {
    assert_eq!(count(&entries(cone), "VERTEX_LOOP"), 1);
    assert_eq!(
        count(&entries(|p| cone(p).max(p.y - 6.0)), "VERTEX_LOOP"),
        0
    );
}

#[test]
fn numbers_have_a_point() {
    let written = [0.0, -0.0, 12.0, -0.125, 1e-7].map(number);
    assert_eq!(written, ["0.", "0.", "1.2E1", "-1.25E-1", "1.E-7"]);
}

#[test]
fn names_are_plain_ascii() {
    assert_eq!(text("it's"), "'it''s'");
    assert_eq!(text("a\\b"), "'a\\\\b'");
    assert_eq!(text("é\n"), "'\\X4\\000000E9\\X0\\\\X4\\0000000A\\X0\\'");
}

/// The block is around the origin, so all its sides face away from that. The wall of its hole faces
/// the axis, and the normal of a cylinder points away from that.
#[test]
fn faces_point_out_of_the_solid() {
    let entries = entries(block);
    let is_forwards = |face: &[&str]| face[0].ends_with(",.T.)");
    let numbers = |entry: &str| -> DVec3 {
        let list = entry.rsplit('(').next().unwrap();
        let list = list.trim_end_matches(')');
        let numbers: Vec<f64> = list.split(',').map(|n| n.parse().unwrap()).collect();
        DVec3::from_slice(&numbers)
    };
    for side in faces_on(&entries, "PLANE(") {
        let plane = side
            .iter()
            .find(|entry| entry.starts_with("PLANE("))
            .unwrap();
        let place = refers_to(&entries[&refers_to(plane)[0]]);
        let [point, normal] = [place[0], place[1]].map(|id| numbers(&entries[&id]));
        assert_eq!(point.dot(normal) > 0.0, is_forwards(&side), "{plane}");
    }
    let walls = faces_on(&entries, "CYLINDRICAL_SURFACE(");
    assert!(walls.len() == 1 && !is_forwards(&walls[0]));
}

/// The top has a hole. Its outer border is the one with four lines, and not the circle.
#[test]
fn the_outer_border_is_around_the_hole() {
    let entries = entries(block);
    let mut with_hole = 0;
    for (id, entry) in &entries {
        let is_outer = entry.starts_with("FACE_OUTER_BOUND(");
        let has_circle = || {
            all_of(&entries, *id)
                .iter()
                .any(|e| e.starts_with("CIRCLE("))
        };
        assert!(!is_outer || !has_circle(), "{entry}");
        with_hole += usize::from(entry.starts_with("FACE_BOUND(") && has_circle());
    }
    // The top and the bottom have one each, and the hole and its bevel have two.
    assert_eq!(with_hole, 6);
}

/// The standard says that a curve has as many knots as it has control points, and one more than its
/// degree besides. Each counts as often as the list beside them says.
#[test]
fn a_spline_has_as_many_knots_as_it_needs() {
    let entries = entries(post_with_hole);
    let splines: Vec<&String> = (entries.values())
        .filter(|entry| entry.starts_with("B_SPLINE"))
        .collect();
    assert_eq!(splines.len(), 2);
    for entry in splines {
        let lists: Vec<Vec<&str>> = (entry.split('(').skip(2))
            .map(|list| list.split(')').next().unwrap().split(',').collect())
            .collect();
        let [controls, times, knots] = &lists[..] else {
            panic!("{entry}")
        };
        let times: Vec<usize> = times.iter().map(|times| times.parse().unwrap()).collect();
        assert_eq!(times.len(), knots.len());
        assert_eq!(times.iter().sum::<usize>(), controls.len() + 3 + 1);
        // It only starts and ends at its first and last control point if those count four times.
        assert_eq!([times[0], times[times.len() - 1]], [4, 4]);
    }
}
