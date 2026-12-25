//! The library's patterns, run on the GPU over the sphere's grid.

use distill_core::SdfGrid;
use glam::{UVec3, Vec2, Vec3};

use super::{
    scripts::{assert_field, grid, run},
    voxels,
};

/// Each pattern, as a script writes it at `q`, and the most it changes by per unit along an
/// axis of `q`.
const PATTERNS: [(&str, f32); 6] = [
    ("wood(q)", 9.0),
    ("cells(q)", 4.0),
    ("hexagons(q.xy, 0.4)", 7.5),
    ("knurl(q.xy)", 2.0),
    ("weave(q.xy)", 6.3),
    ("scales(q.xy)", 16.0),
];

/// `pattern` at every voxel, where `q` is `at`. It is run as a field within a voxel of its
/// surface everywhere, so that bricks hold every value of it.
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

/// So that `around` can wrap them.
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

/// Points at whole and half steps, their height falling evenly to the grooves between.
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
        // The nearest point, on one of two square grids, measured along the diamond's sides.
        let from = |middle: Vec2| {
            let r = (q - middle - (q - middle).round()).abs();
            r.x + r.y
        };
        let height = 1.0 - 2.0 * from(Vec2::ZERO).min(from(Vec2::splat(0.5)));
        Some(p.length() - 1.0 - 0.1 * height)
    });
}

/// Wrapped twelve times round, a turn by a twelfth changes nothing, the seam included.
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

/// On a sphere about the origin the normal is the way out from it, and the three sides'
/// shares add up to 1.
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
