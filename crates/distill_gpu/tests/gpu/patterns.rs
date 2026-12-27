//! Runs the library's patterns on the GPU, over the sphere's grid.

use distill_core::SdfGrid;
use glam::{UVec3, Vec2, Vec3};

use super::{
    scripts::{assert_field, grid, run},
    voxels,
};

/// Each pattern, as a script calls it at `q`, and the most that it can change for each unit
/// along an axis of `q`.
const PATTERNS: [(&str, f32); 6] = [
    ("wood(q)", 9.0),
    ("cells(q)", 4.0),
    ("hexagons(q.xy, 0.4)", 7.5),
    ("knurl(q.xy)", 2.0),
    ("weave(q.xy)", 6.3),
    ("scales(q.xy)", 16.0),
];

/// The value of `pattern` at every voxel, where `at` is the expression for `q`. The pattern runs
/// as a field that is within a voxel of its surface everywhere, so that bricks hold all of its
/// values.
fn heights(grid: &SdfGrid, pattern: &str, at: &str) -> Vec<f32> {
    let source = format!(
        "import distill::pattern::{{around, cells, hexagons, knurl, scales, weave, wood}};
         import distill::script::voxel_size;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {{
             let q = {at};
             return voxel_size() * {pattern};
         }}"
    );
    let values = run(grid, &[(&source, &[])]);
    values.iter().map(|v| v / grid.voxel_size).collect()
}

#[test]
fn patterns_are_heights_from_0_to_1_without_jumps() {
    let grid = grid();
    const SCALE: f32 = 0.5;
    for (pattern, slope) in PATTERNS {
        let heights = heights(&grid, pattern, "p * 0.5");
        let (low, high) = heights
            .iter()
            .fold((f32::MAX, f32::MIN), |(low, high), &h| {
                (low.min(h), high.max(h))
            });
        assert!(low >= -1e-3 && high <= 1.001, "{pattern}: {low} to {high}");
        assert!(
            high - low > 0.7,
            "{pattern} is nearly flat: {low} to {high}"
        );
        let limit = slope * SCALE * grid.voxel_size + 2e-3;
        for v in voxels(&grid) {
            for next in [v + UVec3::X, v + UVec3::Y, v + UVec3::Z] {
                if next.cmpge(grid.resolution).any() {
                    continue;
                }
                let step = heights[grid.linear_index(v)] - heights[grid.linear_index(next)];
                assert!(
                    step.abs() <= limit,
                    "{pattern} jumps by {step} from {v} to {next} (limit {limit})"
                );
            }
        }
    }
}

/// The patterns must repeat so that `around` can wrap them.
#[test]
fn flat_patterns_repeat_every_unit_along_x() {
    let grid = grid();
    for (pattern, _) in PATTERNS
        .iter()
        .filter(|(pattern, _)| pattern.contains("q.xy"))
    {
        let here = heights(&grid, pattern, "p");
        let along = heights(&grid, pattern, "p + vec3<f32>(3.0, 0.0, 0.0)");
        for (a, b) in here.iter().zip(&along) {
            assert!((a - b).abs() < 5e-3, "{pattern}: {a} and {b}");
        }
    }
}

/// There is a point at every whole and half step. The height falls evenly from each to the
/// grooves between them.
#[test]
fn knurls_are_points_in_a_diamond_grid() {
    let grid = grid();
    let values = run(
        &grid,
        &[(
            "import distill::pattern::knurl;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.1 * knurl(p.xy * 2.0); }",
            &[],
        )],
    );
    assert_field(&grid, &values, 1e-4, |_, p| {
        let q = Vec2::new(p.x, p.y) * 2.0;
        // The distance to the nearest point on one of two square grids, measured along the sides
        // of the diamond.
        let from = |middle: Vec2| {
            let r = (q - middle - (q - middle).round()).abs();
            r.x + r.y
        };
        let height = 1.0 - 2.0 * from(Vec2::ZERO).min(from(Vec2::splat(0.5)));
        Some(p.length() - 1.0 - 0.1 * height)
    });
}

/// If a pattern is wrapped twelve times round, turning by a twelfth changes nothing, not even at
/// the seam.
#[test]
fn a_pattern_wrapped_around_meets_itself() {
    let grid = grid();
    let turned =
        "vec3<f32>(around(rotate(p, vec3<f32>(0.0, 1.0, 0.0), 0.52359878), 12.2, 1.0), 0.0)";
    let source = |at: &str| {
        format!(
            "import distill::pattern::{{around, weave}};
             import distill::script::voxel_size;
             import distill::space::rotate;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {{
                 let q = {at};
                 return voxel_size() * weave(q.xy);
             }}"
        )
    };
    let here = run(&grid, &[(&source("around(p, 12.0, 1.0)"), &[])]);
    let there = run(&grid, &[(&source(turned), &[])]);
    for v in voxels(&grid) {
        let p = grid.voxel_center(v);
        if Vec2::new(p.x, p.z).length() < 0.2 {
            continue; // At the axis the pattern is finer than the angles' rounding.
        }
        let i = grid.linear_index(v);
        let (a, b) = (here[i] / grid.voxel_size, there[i] / grid.voxel_size);
        assert!((a - b).abs() < 5e-3, "at {p}: {a} and {b}");
    }
}

/// On a sphere around the origin, the normal points straight away from the origin, and the
/// shares of the three sides add up to 1.
#[test]
fn a_surface_faces_away_from_the_solid() {
    let grid = grid();
    let values = run(
        &grid,
        &[(
            "import distill::pattern::facing;
             import distill::script::surface_normal;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 let n = surface_normal(p);
                 let w = facing(n);
                 return d - 0.1 * (dot(n, p) / length(p)) * (w.x + w.y + w.z);
             }",
            &[],
        )],
    );
    let inner = grid.extent().min_element() / 2.0 - 2.0 * grid.voxel_size;
    assert_field(&grid, &values, 2e-3, |_, p: Vec3| {
        let on_the_field = p.abs().max_element() < inner && p.length() > 0.3;
        on_the_field.then(|| p.length() - 1.1)
    });
}

/// On an egg, a small square of the surface is also a square of the pattern, and gets smaller
/// towards the axis. This is checked for eggs that are taller than wide, wider than tall, and
/// round.
#[test]
fn a_pattern_on_an_egg_keeps_its_proportions() {
    const COUNT: f32 = 12.0;
    let grid = grid();
    for (radius, half_height) in [(0.5, 0.9), (0.9, 0.5), (0.8, 0.8)] {
        // The position up the pattern from `around_egg`, which is the same all the way round.
        let source = format!(
            "import distill::pattern::around_egg;
             import distill::script::voxel_size;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {{
                 return 0.1 * voxel_size() * around_egg(p, {COUNT:?}, {radius:?}, {half_height:?}).y;
             }}"
        );
        let values = run(&grid, &[(&source, &[])]);
        let up = |v: UVec3| values[grid.linear_index(v)] / (0.1 * grid.voxel_size);
        let mut checked = 0;
        for v in voxels(&grid) {
            let p = grid.voxel_center(v);
            let r = Vec2::new(p.x, p.z).length();
            let on = Vec2::new(r / radius, p.y / half_height).length() - 1.0;
            let edge = v.cmplt(UVec3::ONE).any() || (v + 1).cmpge(grid.resolution).any();
            if edge || on.abs() > 0.03 || r < 0.35 * radius {
                continue;
            }
            let slope = Vec3::from_array(
                [UVec3::X, UVec3::Y, UVec3::Z]
                    .map(|axis| (up(v + axis) - up(v - axis)) / (2.0 * grid.voxel_size)),
            );
            let across = COUNT / (std::f32::consts::TAU * r);
            // Only move along the surface.
            let egg = Vec3::new(radius, half_height, radius);
            let ratio = slope.reject_from(p / (egg * egg)).length() / across;
            assert!(
                (ratio - 1.0).abs() < 0.08,
                "{radius} by {half_height}: {ratio} at {p}"
            );
            checked += 1;
        }
        assert!(checked > 100, "{checked}");
    }
}

/// The egg's axis lies on a column of voxels. There, the direction around the axis is undefined
/// and the pattern has no size.
#[test]
fn a_pattern_on_an_egg_is_a_number_along_its_axis() {
    let grid = grid();
    let axis = grid.voxel_center(grid.resolution / 2);
    let source = format!(
        "import distill::pattern::{{around_egg, knurl}};
         fn sdf(p: vec3<f32>, d: f32) -> f32 {{
             let q = p - vec3<f32>({:?}, 0.0, {:?});
             let narrower = min(length(q.xz) / 0.6, 1.0);
             return d - 0.04 * narrower * knurl(around_egg(q, 20.0, 0.6, 0.8));
         }}",
        axis.x, axis.z
    );
    let values = run(&grid, &[(&source, &[])]);
    // The result there is the ball itself, including its tips.
    assert_field(&grid, &values, 1e-3, |v, p| {
        let on_axis = v.x == grid.resolution.x / 2 && v.z == grid.resolution.z / 2;
        on_axis.then_some(p.length() - 1.0)
    });
}
