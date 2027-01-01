//! Runs scripts on the GPU, starting from the exact field of a sphere, and checks the results
//! against the values that they should compute.

use distill_core::{BAND_VOXELS, BRICK, Field, LengthUnit, ModelUnit, SdfGrid, SparseField};
use distill_gpu::{
    Band, BrickTally, ReadbackError, ScriptStep, SparseSdf, StepRunner, read_sparse,
};
use distill_script::Script;
use glam::{UVec3, Vec2, Vec3, Vec3Swizzles};

use super::{
    UNCHANGED, compiled, gpu, grid_around, made, record, sampled,
    shapes::{cuboid, turned_back},
    voxels,
};

const RADIUS: f32 = 1.0;

/// A grid around the unit sphere. 37 is not a multiple of the workgroup size, and rows of this
/// length need padding when they are read back.
pub(super) fn grid() -> SdfGrid {
    grid_around(RADIUS, 37, 4)
}

fn sphere(p: Vec3) -> f32 {
    p.length() - RADIUS
}

/// `script` built with `values`, for a model whose units are a centimetre long. The examples in
/// the library's docs use lengths of a few millimetres, which are a part of a unit then.
fn build(
    device: &wgpu::Device,
    runner: &StepRunner,
    script: &Script,
    values: &[(&str, f64)],
) -> ScriptStep {
    let values = script.values_on(ModelUnit::new(1.0, LengthUnit::Centimetres).ok(), values);
    let values = values.unwrap_or_else(|e| panic!("{e}"));
    made(ScriptStep::new(device, runner, script, values))
}

/// What `step` makes of the sphere's field, at every voxel.
fn run_step(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    runner: &StepRunner,
    grid: &SdfGrid,
    step: &ScriptStep,
) -> Vec<f32> {
    let input = sampled(grid, sphere);
    let output = SparseSdf::new(device, grid, input.cell_count() as u32).unwrap();
    let input = SparseSdf::upload(device, queue, &input).unwrap();
    let mut encoder = device.create_command_encoder(&Default::default());
    let (input, banded) = (input.banded(Band::SURFACE), output.banded(Band::SURFACE));
    record(
        device,
        &mut encoder,
        &runner.work(device, step, input, banded),
    );
    queue.submit([encoder.finish()]);
    let read = read_sparse(device, queue, &output).unwrap();
    let field = Field::sparse(&read);
    voxels(grid).map(|v| field.at(v)).collect()
}

/// Runs `steps` on the GPU, starting from the sphere's field, stored as a sparse field. Each
/// step reads the field that the one before it wrote. Returns the result's value at every voxel.
pub(super) fn run(grid: &SdfGrid, steps: &[(&str, &[(&str, f64)])]) -> Vec<f32> {
    let (device, queue) = gpu();
    let input = sampled(grid, sphere);
    // Make room for a brick in every cell, so that no step runs out.
    let cells = input.cell_count() as u32;
    let fields = [
        SparseSdf::upload(&device, &queue, &input).unwrap(),
        SparseSdf::new(&device, grid, cells).unwrap(),
        SparseSdf::new(&device, grid, cells).unwrap(),
    ];
    let runner = made(StepRunner::new(&device));
    let mut encoder = device.create_command_encoder(&Default::default());
    let mut last = 0;
    for (i, (source, values)) in steps.iter().enumerate() {
        let script = compiled(source);
        let step = build(&device, &runner, &script, values);
        let output = 1 + i % 2;
        record(
            &device,
            &mut encoder,
            &runner.work(
                &device,
                &step,
                fields[last].banded(Band::SURFACE),
                fields[output].banded(Band::SURFACE),
            ),
        );
        last = output;
    }
    queue.submit([encoder.finish()]);
    let read = read_sparse(&device, &queue, &fields[last]).unwrap();
    let field = Field::sparse(&read);
    voxels(grid).map(|v| field.at(v)).collect()
}

/// Checks every voxel against `expected`, and skips those for which it returns `None`.
///
/// Within the band around the surface, bricks hold the output. There, the value may be wrong by
/// `tolerance`, plus what storing the input and the output as half floats can change: up to
/// 1/2048 of each, carried through the script. Past the band, the output is interpolated from
/// the corners of its cells. There, it only has to be on the right side of the surface, and
/// right to within a cell.
pub(super) fn assert_field(
    grid: &SdfGrid,
    values: &[f32],
    tolerance: f32,
    expected: impl Fn(UVec3, Vec3) -> Option<f32>,
) {
    let band = BAND_VOXELS * grid.voxel_size;
    let cell = BRICK as f32 * grid.voxel_size;
    for voxel in voxels(grid) {
        let p = grid.voxel_center(voxel);
        let Some(expected) = expected(voxel, p) else {
            continue;
        };
        let value = values[grid.linear_index(voxel)];
        let rounding = 2.0 * expected.abs().max(sphere(p).abs()) / 2048.0;
        if expected.abs() > band + tolerance + rounding {
            assert!(
                (value < 0.0) == (expected < 0.0) && (value - expected).abs() <= cell + tolerance,
                "voxel {voxel} at {p}, past the band: {value}, expected {expected}"
            );
            continue;
        }
        assert!(
            (value - expected).abs() <= tolerance + rounding,
            "voxel {voxel} at {p}: {value}, expected {expected}"
        );
    }
}

/// Steps that pass their input through keep it exactly, no matter how many there are. Converting
/// a value to model units and back can make it slightly smaller. It must then be rounded back to
/// what it was. A GPU that cuts values off would instead lower it by one half-float step each
/// time.
///
/// The result is compared with that of a single such step, not with the input. The input's
/// corners hold exact distances, but where a brick holds a corner, a step reads the brick's half
/// float.
#[test]
fn the_identity_returns_its_input() {
    let grid = grid();
    let identity = (UNCHANGED, &[][..]);
    let input = run(&grid, &[identity]);
    let values = run(&grid, &[identity; 8]);
    for (i, (value, input)) in values.iter().zip(&input).enumerate() {
        assert_eq!(
            value.to_bits(),
            input.to_bits(),
            "voxel {i}: {value}, was {input}"
        );
    }
}

/// If a script returns NaN, its input is used instead, and infinity becomes the length of the
/// grid's diagonal. The preview and the mesher therefore always read a number that fits the
/// grid.
#[test]
fn values_that_are_not_finite_are_made_so() {
    let grid = grid();
    let script = "
        fn sdf(p: vec3<f32>, d: f32) -> f32 {
            if (p.x < -0.3) { return sqrt(p.x); }
            if (p.y > 0.3) { return exp(1000.0 * p.y); }
            if (p.y < -0.3) { return -exp(-1000.0 * p.y); }
            return d;
        }
    ";
    let values = run(&grid, &[(script, &[])]);
    let diagonal = grid.extent().length();
    // This field jumps, so between corners far from the surface it is not what the script would
    // return. Only check where the script ran: at the corners, and in the bricks, which are kept
    // because of the input's surface.
    let last = grid.resolution - 1;
    let ran = |v: UVec3, p: Vec3| {
        let corner = (v % BRICK).cmpeq(UVec3::ZERO) | v.cmpeq(last);
        corner.all() || sphere(p).abs() <= BAND_VOXELS * grid.voxel_size
    };
    assert_field(&grid, &values, 1e-4 * diagonal, |v, p| {
        ran(v, p).then_some(if p.x < -0.3 {
            sphere(p)
        } else if p.y > 0.3 {
            diagonal
        } else if p.y < -0.3 {
            -diagonal
        } else {
            sphere(p)
        })
    });
}

const OFFSET: &str = "
    override amount: f32 = 0.1;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }
";

#[test]
fn parameters_take_their_values_or_defaults() {
    let grid = grid();
    for (values, amount) in [(&[][..], 0.1), (&[("amount", 0.25)][..], 0.25)] {
        let result = run(&grid, &[(OFFSET, values)]);
        assert_field(&grid, &result, 1e-6, |_, p| Some(sphere(p) - amount));
    }
}

/// The steps alternate between two textures, and each reads what the one before it wrote.
#[test]
fn steps_chain() {
    let grid = grid();
    let values = run(
        &grid,
        &[
            (OFFSET, &[("amount", 0.1)]),
            (OFFSET, &[("amount", 0.2)]),
            (
                "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d * 2.0; }",
                &[],
            ),
        ],
    );
    // There are two more steps that round their results than `assert_field` allows for. Each
    // adds an error of up to 1/2048 of values below 3, and the last step doubles the errors
    // before it.
    assert_field(&grid, &values, 4.0 * 3.0 / 2048.0, |_, p| {
        Some((sphere(p) - 0.3) * 2.0)
    });
}

/// `sample_sdf` interpolates linearly between the eight voxel centres around a point.
#[test]
fn sample_sdf_interpolates_between_voxels() {
    let grid = grid();
    let shift = Vec3::new(0.25, -0.1, 0.05);
    let values = run(
        &grid,
        &[(
            "import distill::script::sample_sdf;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 return sample_sdf(p - vec3<f32>(0.25, -0.1, 0.05));
             }",
            &[],
        )],
    );
    let input: Vec<f32> = voxels(&grid)
        .map(|v| sphere(grid.voxel_center(v)))
        .collect();
    let last = grid.resolution.as_ivec3() - 1;
    let at = |x: i32, y: i32, z: i32| {
        let clamped = glam::IVec3::new(x, y, z).clamp(glam::IVec3::ZERO, last);
        input[grid.linear_index(clamped.as_uvec3())]
    };
    assert_field(&grid, &values, 1e-5, |_, p| {
        let g = (p - shift - grid.min) / grid.voxel_size - 0.5;
        let base = g.floor();
        let f = (g - base).clamp(Vec3::ZERO, Vec3::ONE);
        let i = base.as_ivec3();
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let x = |y, z| {
            lerp(
                at(i.x, i.y + y, i.z + z),
                at(i.x + 1, i.y + y, i.z + z),
                f.x,
            )
        };
        Some(lerp(
            lerp(x(0, 0), x(1, 0), f.y),
            lerp(x(0, 1), x(1, 1), f.y),
            f.z,
        ))
    });

    // Away from the sphere's centre, its field is close to linear, so the result is the moved
    // sphere to within a fraction of a voxel.
    assert_field(&grid, &values, 0.05 * grid.voxel_size, |_, p| {
        let q = p - shift;
        // Only check between the outermost voxel centres. Past them, the field has the value at
        // the edge.
        let half = Vec3::splat(grid.voxel_size / 2.0);
        let bounds = grid.bounds();
        let inside = q.cmpge(bounds.min + half).all() && q.cmple(bounds.max - half).all();
        (q.length() > 0.5 && inside).then(|| sphere(q))
    });
}

/// Outside the grid, `sample_sdf` returns the value of the nearest voxel at the edge.
#[test]
fn sample_sdf_holds_the_edge_outside_the_grid() {
    let grid = grid();
    let values = run(
        &grid,
        &[(
            "import distill::script::sample_sdf;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 return sample_sdf(p + vec3<f32>(100.0, 0.0, 0.0));
             }",
            &[],
        )],
    );
    let last = grid.resolution.x - 1;
    assert_field(&grid, &values, 1e-6, |voxel, _| {
        Some(sphere(
            grid.voxel_center(UVec3::new(last, voxel.y, voxel.z)),
        ))
    });
}

#[test]
fn the_library_matches_its_formulas() {
    let grid = grid();
    let values = run(
        &grid,
        &[(
            "import distill::sdf::{sphere, box, op_smooth_union, op_difference};
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 let ball = sphere(p - vec3<f32>(0.8, 0.0, 0.0), 0.5);
                 let cut = box(p - vec3<f32>(0.0, 0.9, 0.0), vec3<f32>(0.3, 0.2, 0.4));
                 return op_difference(op_smooth_union(d, ball, 0.2), cut);
             }",
            &[],
        )],
    );
    let smooth_union = |a: f32, b: f32, k: f32| {
        let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
        b + (a - b) * h - k * h * (1.0 - h)
    };
    let cuboid = |p: Vec3, half: Vec3| {
        let q = p.abs() - half;
        q.max(Vec3::ZERO).length() + q.max_element().min(0.0)
    };
    assert_field(&grid, &values, 1e-5, |_, p| {
        let ball = (p - Vec3::new(0.8, 0.0, 0.0)).length() - 0.5;
        let cut = cuboid(p - Vec3::new(0.0, 0.9, 0.0), Vec3::new(0.3, 0.2, 0.4));
        Some(smooth_union(sphere(p), ball, 0.2).max(-cut))
    });
}

/// Runs `script` on the sphere grid and checks every voxel against `expected`.
fn check(script: &str, tolerance: f32, expected: impl Fn(Vec3) -> f32) {
    let grid = grid();
    let values = run(&grid, &[(script, &[])]);
    assert_field(&grid, &values, tolerance, |_, p| Some(expected(p)));
}

/// How far `(x, y)` is from the surface of a solid with an inward corner. The solid is where x or y
/// is below 0, and the corner is filled up to a circle of this `radius` that touches both sides.
fn filled_corner(x: f32, y: f32, radius: f32) -> f32 {
    let past_the_circle = x > radius || y > radius;
    if past_the_circle {
        return x.min(y);
    }
    radius - Vec2::new(x - radius, y - radius).length()
}

/// The surfaces meet at right angles here: a floor and a wall, and a floor and a round post.
#[test]
fn a_round_fillet_has_its_radius() {
    for radius in [0.0, 0.1, 0.4] {
        let between = |wall: &str| {
            format!(
                "import distill::sdf::op_round_union;
                 fn sdf(p: vec3<f32>, d: f32) -> f32 {{
                     return op_round_union(p.y + 0.3, {wall}, {radius:?});
                 }}"
            )
        };
        check(&between("p.x + 0.2"), 1e-5, |p| {
            filled_corner(p.y + 0.3, p.x + 0.2, radius)
        });
        check(&between("length(p.xz) - 0.3"), 1e-5, |p| {
            filled_corner(p.y + 0.3, Vec2::new(p.x, p.z).length() - 0.3, radius)
        });
    }
}

/// An edge that is rounded off is a filled corner turned inside out.
#[test]
fn a_rounded_edge_has_its_radius() {
    let rounded = |call: &str| {
        format!(
            "import distill::sdf::{{op_round_intersection, op_round_difference}};
             fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return {call}; }}"
        )
    };
    let edge = |p: Vec3| -filled_corner(0.3 - p.y, 0.2 - p.x, 0.25);
    let kept = rounded("op_round_intersection(p.y - 0.3, p.x - 0.2, 0.25)");
    check(&kept, 1e-5, edge);
    let cut = rounded("op_round_difference(p.y - 0.3, 0.2 - p.x, 0.25)");
    check(&cut, 1e-5, edge);
}

/// An L shape, with an inward corner: a square with a quarter cut away.
#[test]
fn a_polygon_is_the_distance_to_its_sides() {
    for backwards in [false, true] {
        let corners = [
            (-0.6, -0.6),
            (0.6, -0.6),
            (0.6, 0.0),
            (0.0, 0.0),
            (0.0, 0.6),
            (-0.6, 0.6),
        ];
        let set: String = (corners.iter().enumerate())
            .map(|(i, (x, y))| {
                let i = if backwards { 5 - i } else { i };
                format!("corners[{i}] = vec2<f32>({x:?}, {y:?});")
            })
            .collect();
        let script = format!(
            "import distill::sdf::{{polygon, raised}};
             fn sdf(p: vec3<f32>, d: f32) -> f32 {{
                 var corners: array<vec2<f32>, 16>;
                 {set}
                 return raised(polygon(p.xy, corners, 6u), p.z, 0.3);
             }}"
        );
        check(&script, 1e-5, |p| {
            let slab = |center: Vec3, half: Vec3| cuboid(p - center, half);
            let low = slab(Vec3::new(0.0, -0.3, 0.0), Vec3::new(0.6, 0.3, 0.3));
            let left = slab(Vec3::new(-0.3, 0.0, 0.0), Vec3::new(0.3, 0.6, 0.3));
            if low.min(left) > 0.0 {
                return low.min(left);
            }
            // Inside, this is the distance to the nearest side, end or inward corner.
            let to_corner = Vec2::new(p.x.min(0.0), p.y.min(0.0)).length();
            let sides = [
                p.x + 0.6,
                p.y + 0.6,
                0.6 - p.x,
                0.6 - p.y,
                0.3 - p.z.abs(),
                to_corner,
            ];
            -sides.into_iter().fold(f32::MAX, f32::min)
        });
    }
}

/// Five balls on a ring, with two on each side of the one at +x.
#[test]
fn copies_go_round_from_the_x_axis() {
    check(
        "import distill::sdf::sphere;
         import distill::space::repeat_around;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return sphere(repeat_around(p, 0.6, 2.0) - vec3<f32>(0.8, 0.1, 0.0), 0.15);
         }",
        1e-5,
        |p| {
            let balls = (-2..=2).map(|copy| {
                let (sin, cos) = (0.6 * copy as f32).sin_cos();
                (p - Vec3::new(0.8 * cos, 0.1, -0.8 * sin)).length() - 0.15
            });
            // On the opposite side of the axis, the angle decides which ball is the nearest.
            balls.fold(f32::MAX, f32::min)
        },
    );
}

/// The expected curve is found by moving along it in small steps.
#[test]
fn what_is_laid_along_a_curve_keeps_its_length() {
    let (a, b, c) = (
        Vec3::new(-0.7, -0.4, 0.1),
        Vec3::new(0.0, 0.8, -0.2),
        Vec3::new(0.6, -0.3, 0.3),
    );
    let at = |t: f32| a.lerp(b, t).lerp(b.lerp(c, t), t);
    const STEPS: usize = 4000;
    let points: Vec<Vec3> = (0..=STEPS).map(|i| at(i as f32 / STEPS as f32)).collect();
    let mut along = vec![0.0_f64];
    for pair in points.windows(2) {
        along.push(along.last().unwrap() + f64::from(pair[0].distance(pair[1])));
    }
    let total = along[STEPS];
    // There are three balls: one in the middle, and one halfway from there to each end.
    let balls: Vec<Vec3> = [0.25, 0.5, 0.75]
        .map(|part| points[along.partition_point(|l| *l < part * total)])
        .to_vec();
    let vector = |v: Vec3| format!("vec3<f32>({:?}, {:?}, {:?})", v.x, v.y, v.z);
    let curve = format!("{}, {}, {}", vector(a), vector(b), vector(c));
    let script = format!(
        "import distill::sdf::{{op_union, sphere}};
         import distill::space::{{along_curve, curve_length, repeat}};
         fn sdf(p: vec3<f32>, d: f32) -> f32 {{
             let q = along_curve(p, {curve});
             let spacing = vec3<f32>(0.25 * curve_length({curve}), 1.0, 1.0);
             let tube = length(q.yz) - 0.05;
             return op_union(tube, sphere(repeat(q, spacing, vec3<f32>(1.0, 0.0, 0.0)), 0.12));
         }}"
    );
    let grid = grid();
    let values = run(&grid, &[(&script, &[])]);
    assert_field(&grid, &values, 0.01, |_, p| {
        let ball = |center: &Vec3| p.distance(*center) - 0.12;
        let near = balls.iter().map(ball).fold(f32::MAX, f32::min);
        let tube = points
            .iter()
            .step_by(20)
            .map(|q| p.distance(*q))
            .fold(f32::MAX, f32::min);
        // Check on the surface of a ball, which bends with the curve. Stay away from the ends,
        // as the tube continues past them.
        let past = p.distance(a).min(p.distance(c)) < 0.4;
        (!past && near.min(tube - 0.05).abs() < 0.03).then_some(near.min(tube - 0.05))
    });
}

/// If a curve is pulled towards one of its own ends, it is straight and comes to a stop there. A
/// shape laid along it must still have a square end, and must continue in the same direction.
#[test]
fn a_curve_may_be_pulled_towards_an_end() {
    // This is far from the origin, where rounding matters most, and is then moved back to the
    // grid.
    let a = Vec3::new(1.1, 0.7, 0.3);
    let along = Vec3::new(0.7, 0.3, 0.1);
    let c = a + along;
    let vector = |v: Vec3| format!("vec3<f32>({:?}, {:?}, {:?})", v.x, v.y, v.z);
    for b in [a, c] {
        // The shape is long enough to reach 0.2 past each end. It is round, because the curve
        // does not define which direction is up.
        let script = format!(
            "import distill::sdf::raised;
             import distill::space::along_curve;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {{
                 let q = along_curve(p + {}, {}, {}, {});
                 return raised(length(q.yz) - 0.2, q.x, {:?});
             }}",
            vector(a.midpoint(c)),
            vector(a),
            vector(b),
            vector(c),
            0.5 * along.length() + 0.2,
        );
        check(&script, 2e-3, |p| {
            let x = p.dot(along.normalize());
            let side = p.reject_from(along).length() - 0.2;
            let end = x.abs() - 0.5 * along.length() - 0.2;
            side.max(end).min(0.0) + Vec2::new(side, end).max(Vec2::ZERO).length()
        });
    }
}

#[test]
fn a_curve_may_be_straight() {
    check(
        "import distill::sdf::box;
         import distill::space::along_curve;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let a = vec3<f32>(-0.6, 0.0, 0.0);
             let q = along_curve(p, a, vec3<f32>(0.0), -a);
             return box(q, vec3<f32>(0.8, 0.2, 0.2));
         }",
        1e-4,
        |p| cuboid(p, Vec3::new(0.8, 0.2, 0.2)),
    );
}

#[test]
fn the_shapes_match_their_formulas() {
    check(
        "import distill::sdf::{round_box, cylinder, capsule, op_union};
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let rounded = round_box(p - vec3<f32>(0.4, 0.0, 0.0), vec3<f32>(0.3, 0.2, 0.25), 0.1);
             let can = cylinder(p + vec3<f32>(0.4, 0.0, 0.0), 0.3, 0.5);
             let rod = capsule(p, vec3<f32>(-0.6, 0.6, 0.0), vec3<f32>(0.6, 0.7, 0.2), 0.1);
             return op_union(op_union(rounded, can), rod);
         }",
        1e-5,
        |p| {
            let rounded = cuboid(p - Vec3::new(0.4, 0.0, 0.0), Vec3::new(0.2, 0.1, 0.15)) - 0.1;
            let q = p + Vec3::new(0.4, 0.0, 0.0);
            let q = glam::Vec2::new(q.xz().length(), q.y).abs() - glam::Vec2::new(0.3, 0.5);
            let can = q.max_element().min(0.0) + q.max(glam::Vec2::ZERO).length();
            let (a, b) = (Vec3::new(-0.6, 0.6, 0.0), Vec3::new(0.6, 0.7, 0.2));
            let h = ((p - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
            let rod = (p - a - (b - a) * h).length() - 0.1;
            rounded.min(can).min(rod)
        },
    );
}

/// The distance to a solid whose cross-section is the convex `outline`, with its corners in
/// counterclockwise order. The solid reaches `half` in both directions along its axis. The
/// distance is worked out from each side separately.
fn convex(outline: &[Vec2], q: Vec2, along: f32, half: f32) -> f32 {
    let sides = (0..outline.len()).map(|i| (outline[i], outline[(i + 1) % outline.len()]));
    let (mut nearest, mut inside) = (f32::INFINITY, true);
    for (a, b) in sides {
        let t = ((q - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
        nearest = nearest.min(q.distance(a + (b - a) * t));
        inside &= (b - a).perp_dot(q - a) > 0.0;
    }
    let flat = Vec2::new(if inside { -nearest } else { nearest }, along.abs() - half);
    flat.max_element().min(0.0) + flat.max(Vec2::ZERO).length()
}

#[test]
fn a_prism_has_its_sides_alike_and_one_facing_forward() {
    for sides in [3_u8, 4, 5, 6] {
        let script = format!(
            "import distill::sdf::prism;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return prism(p, 0.7, 0.4, {sides}.0); }}"
        );
        // The corners start on both sides of +z, and continue round from +z to +x.
        let turn = std::f32::consts::TAU / f32::from(sides);
        let corners: Vec<Vec2> = (0..sides)
            .map(|i| 0.7 * Vec2::from_angle((f32::from(i) + 0.5) * turn))
            .collect();
        check(&script, 1e-5, |p| convex(&corners, p.zx(), p.y, 0.4));
    }
}

#[test]
fn a_wedge_slopes_down_to_the_front() {
    check(
        "import distill::sdf::wedge;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return wedge(p, vec3<f32>(0.3, 0.4, 0.7)); }",
        1e-5,
        |p| {
            let corners = [(-0.7, -0.4), (0.7, -0.4), (-0.7, 0.4)].map(Vec2::from);
            convex(&corners, p.zy(), p.x, 0.3)
        },
    );
}

#[test]
fn a_tube_is_a_wall_between_two_circles() {
    check(
        "import distill::sdf::tube;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return tube(p, 0.7, 0.2, 0.5); }",
        1e-5,
        |p| {
            let r = p.xz().length();
            let flat = Vec2::new((r - 0.7).max(0.5 - r), p.y.abs() - 0.5);
            flat.max_element().min(0.0) + flat.max(Vec2::ZERO).length()
        },
    );
}

/// This happens when a user drags the parts of a direction down to 0, one after another. The
/// parts are parameters, so that the compiler cannot work anything out in advance.
#[test]
fn a_direction_of_no_length_is_up() {
    let grid = grid();
    let shown = |place: &str, y: f64| {
        let script = format!(
            "import distill::sdf::{{box, plane}};
             import distill::space::{{onto, unit, upright}};
             override y: f32 = 0.0;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {{
                 let direction = vec3<f32>(0.0, y, 0.0);
                 return {place};
             }}"
        );
        run(&grid, &[(&script, &[("y", y)])])
    };
    for place in [
        "plane(p, unit(direction), 0.1)",
        "box(onto(p, vec3<f32>(0.1), direction, 0.4), vec3<f32>(0.3, 0.2, 0.5))",
        "box(upright(p, vec3<f32>(0.1), direction, 0.4), vec3<f32>(0.3, 0.2, 0.5))",
    ] {
        let nowhere = shown(place, 0.0);
        assert!(nowhere.iter().all(|value| value.is_finite()), "{place}");
        assert_eq!(nowhere, shown(place, 1.0), "{place}");
    }
}

/// This happens when a user drags the sizes of a shape down to 0. The shape disappears, and the
/// rest of the field stays.
#[test]
fn shapes_of_no_size_are_still_shapes() {
    let grid = grid();
    for shape in [
        "capsule(p, vec3<f32>(0.0), vec3<f32>(0.0), 0.0)",
        "cone(p, 0.0, 0.3, 0.3)",
        "cone(p, 0.0, 0.0, 0.0)",
        "wedge(p, vec3<f32>(0.3, 0.0, 0.0))",
        "wedge(p, vec3<f32>(0.0))",
    ] {
        let script = format!(
            "import distill::sdf::{{capsule, cone, wedge}};
             override none: f32 = 0.0;
             fn sdf(at: vec3<f32>, d: f32) -> f32 {{ let p = at + none; return {shape}; }}"
        );
        let values = run(&grid, &[(&script, &[])]);
        let is_outside = values
            .iter()
            .all(|value| value.is_finite() && *value >= 0.0);
        assert!(is_outside, "{shape}");
    }
}

/// The cone's distance is checked where it is easy to work out: on its axis, near its flat ends.
/// The sign is checked everywhere, against whether the point is inside.
#[test]
fn the_cone_is_inside_where_it_should_be() {
    let grid = grid();
    let values = run(
        &grid,
        &[(
            "import distill::sdf::cone;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return cone(p, 0.5, 0.6, 0.2); }",
            &[],
        )],
    );
    for voxel in voxels(&grid) {
        let p = grid.voxel_center(voxel);
        let value = values[grid.linear_index(voxel)];
        // The radius at height y goes from 0.6 at the bottom to 0.2 at the top.
        let radius = 0.6 + (0.2 - 0.6) * (p.y + 0.5);
        let r = p.xz().length();
        let margin = 0.02;
        if p.y.abs() < 0.5 - margin && r < radius - margin {
            assert!(value < 0.0, "{p} is inside the cone: {value}");
        } else if p.y.abs() > 0.5 + margin || r > radius + margin {
            assert!(value > 0.0, "{p} is outside the cone: {value}");
        }
        if r < 0.15 && p.y > 0.5 {
            assert!(
                (value - (p.y - 0.5)).abs() < 1e-4 + value.abs() / 2048.0,
                "above the top at {p}: {value}"
            );
        }
    }
}

/// The ellipsoid matches its formula. Near the centre, the formula's value depends on the
/// direction, so there the result only has to be finite and inside.
#[test]
fn the_ellipsoid_matches_its_formula() {
    let grid = grid();
    let values = run(
        &grid,
        &[(
            "import distill::sdf::ellipsoid;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return ellipsoid(p, vec3<f32>(0.8, 0.4, 0.6)); }",
            &[],
        )],
    );
    let radii = Vec3::new(0.8, 0.4, 0.6);
    assert_field(&grid, &values, 1e-5, |_, p| {
        let k0 = (p / radii).length();
        let k1 = (p / (radii * radii)).length();
        (p.length() > grid.voxel_size / 2.0).then_some(k0 * (k0 - 1.0) / k1)
    });
    let centre = values[grid.linear_index(grid.resolution / 2)];
    assert!(centre.is_finite() && centre < 0.0, "the centre: {centre}");
}

#[test]
fn rotate_and_mirror_move_a_shape_as_they_say() {
    let axis = Vec3::new(1.0, 2.0, 0.5).normalize();
    check(
        "import distill::sdf::{box, op_union};
         import distill::space::{rotate, mirror};
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let axis = normalize(vec3<f32>(1.0, 2.0, 0.5));
             let turned = box(rotate(p, axis, 0.7), vec3<f32>(0.5, 0.2, 0.3));
             let q = mirror(p, vec3<f32>(1.0, 0.0, 0.0), 0.1);
             let mirrored = box(q - vec3<f32>(0.5, 0.6, 0.0), vec3<f32>(0.15));
             return op_union(turned, mirrored);
         }",
        1e-5,
        |p| {
            let turned = cuboid(turned_back(p, axis, 0.7), Vec3::new(0.5, 0.2, 0.3));
            let behind = (p.x - 0.1).min(0.0);
            let q = p - 2.0 * behind * Vec3::X;
            let mirrored = cuboid(q - Vec3::new(0.5, 0.6, 0.0), Vec3::splat(0.15));
            turned.min(mirrored)
        },
    );
}

/// A quarter turn moves a box from one axis to the next, as the docs of `rotate` say. The boxes
/// start along +y, +z and +x, centred 0.5 out, and each has its own length so that they can be
/// told apart.
#[test]
fn rotate_turns_counterclockwise_about_its_axis() {
    check(
        "import distill::sdf::{box, op_union};
         import distill::space::rotate;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let about_x = rotate(p, vec3<f32>(1.0, 0.0, 0.0), 1.5707963);
             let about_y = rotate(p, vec3<f32>(0.0, 1.0, 0.0), 1.5707963);
             let about_z = rotate(p, vec3<f32>(0.0, 0.0, 1.0), 1.5707963);
             let from_y = box(about_x - vec3<f32>(0.0, 0.5, 0.0), vec3<f32>(0.1, 0.3, 0.1));
             let from_z = box(about_y - vec3<f32>(0.0, 0.0, 0.5), vec3<f32>(0.1, 0.1, 0.2));
             let from_x = box(about_z - vec3<f32>(0.5, 0.0, 0.0), vec3<f32>(0.25, 0.1, 0.1));
             return op_union(op_union(from_y, from_z), from_x);
         }",
        1e-5,
        |p| {
            let to_z = cuboid(p - Vec3::Z * 0.5, Vec3::new(0.1, 0.1, 0.3));
            let to_x = cuboid(p - Vec3::X * 0.5, Vec3::new(0.2, 0.1, 0.1));
            let to_y = cuboid(p - Vec3::Y * 0.5, Vec3::new(0.1, 0.25, 0.1));
            to_z.min(to_x).min(to_y)
        },
    );
}

/// When the direction is up, the shape is only moved and turned. When it is +x, the shape's top
/// points there.
#[test]
fn upright_points_a_shapes_top_where_it_says() {
    let shape = "import distill::sdf::box;
        import distill::space::upright;
        fn sdf(p: vec3<f32>, d: f32) -> f32 {
            let q = upright(p, vec3<f32>(0.1, -0.2, 0.0), DIRECTION, TURN);
            return box(q - vec3<f32>(0.1, 0.4, 0.2), vec3<f32>(0.1, 0.3, 0.2));
        }";
    let script = |direction, turn| shape.replace("DIRECTION", direction).replace("TURN", turn);
    let offset = Vec3::new(0.1, 0.4, 0.2);
    let half = Vec3::new(0.1, 0.3, 0.2);
    let from_middle = |p: Vec3| p - Vec3::new(0.1, -0.2, 0.0);
    check(&script("vec3<f32>(0.0, 2.0, 0.0)", "0.7"), 1e-5, |p| {
        cuboid(turned_back(from_middle(p), Vec3::Y, 0.7) - offset, half)
    });
    check(&script("vec3<f32>(3.0, 0.0, 0.0)", "0.0"), 1e-5, |p| {
        let q = from_middle(p);
        cuboid(Vec3::new(-q.z, q.x, -q.y) - offset, half)
    });
}

#[test]
fn combine_is_a_union_subtraction_or_intersection() {
    let ball = |p: Vec3| (p - Vec3::X).length() - 0.6;
    let smooth = |a: f32, b: f32, k: f32| {
        let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
        b + (a - b) * h - k * h * (1.0 - h)
    };
    for blend in [0.0, 0.2] {
        for operation in 0..3 {
            let script = format!(
                "import distill::sdf::{{combine, sphere}};
                 fn sdf(p: vec3<f32>, d: f32) -> f32 {{
                     let ball = sphere(p - vec3<f32>(1.0, 0.0, 0.0), 0.6);
                     return combine(d, ball, {operation}u, {blend:?});
                 }}"
            );
            let join = |a: f32, b: f32| {
                if blend > 0.0 {
                    smooth(a, b, blend)
                } else {
                    a.min(b)
                }
            };
            check(&script, 1e-5, |p| match operation {
                0 => join(sphere(p), ball(p)),
                1 => -join(-sphere(p), ball(p)),
                _ => -join(-sphere(p), -ball(p)),
            });
        }
    }
}

#[test]
fn repeat_copies_a_shape_a_limited_number_of_times() {
    check(
        "import distill::sdf::sphere;
         import distill::space::repeat;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let q = repeat(p, vec3<f32>(0.5, 1.0, 1.0), vec3<f32>(1.0, 0.0, 0.0));
             return sphere(q, 0.15);
         }",
        1e-5,
        |p| {
            // There are copies at x = -0.5, 0 and 0.5.
            [-0.5, 0.0, 0.5]
                .iter()
                .map(|x| (p - Vec3::new(*x, 0.0, 0.0)).length() - 0.15)
                .fold(f32::INFINITY, f32::min)
        },
    );
}

#[test]
fn twist_turns_each_slice() {
    check(
        "import distill::sdf::box;
         import distill::space::twist;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return box(twist(p, 1.5), vec3<f32>(0.6, 0.8, 0.2));
         }",
        1e-5,
        |p| cuboid(turned_back(p, Vec3::Y, 1.5 * p.y), Vec3::new(0.6, 0.8, 0.2)),
    );
}

/// The x axis becomes a circle around the middle of the bend. Each point stays as far along it
/// as it was.
#[test]
fn bend_makes_an_arc() {
    // A slight bend is almost straight, and must be just as exact.
    for rate in [0.8_f32, -0.8, 1e-6, -1e-6, 0.0] {
        let script = format!(
            "import distill::space::bend;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return length(bend(p, {rate:?}).yz) - 0.1; }}"
        );
        check(&script, 1e-5, |p| {
            // The distance to the circle that the x axis becomes, or to the axis itself if it is
            // not bent.
            let across = match rate {
                _ if rate.abs() < 1e-3 => p.y,
                _ => p.truncate().distance(Vec2::new(0.0, 1.0 / rate)) - 1.0 / rate.abs(),
            };
            across.hypot(p.z) - 0.1
        });
        let script = format!(
            "import distill::space::bend;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return bend(p, {rate:?}).x; }}"
        );
        check(&script, 1e-5, |p| {
            // The length along that circle to the point nearest to `p`.
            let middle = Vec2::new(0.0, 1.0 / rate);
            match rate {
                _ if rate.abs() < 1e-3 => p.x,
                _ => {
                    let (from, to) = (-middle, p.truncate() - middle);
                    from.perp_dot(to).atan2(from.dot(to)) / rate
                }
            }
        });
    }
}

/// A box has the width, height and depth that `onto` describes: across the direction that it
/// faces, upright, and turned counterclockwise as seen from in front.
#[test]
fn shapes_are_placed_facing_a_way() {
    let grid = grid();
    let half = Vec3::new(0.6, 0.3, 0.15);
    let center = Vec3::new(0.1, -0.2, 0.05);
    let turn = 0.4_f32;
    // Each direction to face, and where the right side and the top then point if the box is not
    // turned.
    let slant = Vec3::new(0.6, 0.0, 0.8);
    let ways = [
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::X, -Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::X, -Vec3::Z),
        (-Vec3::Y, -Vec3::X, -Vec3::Z),
        (slant, Vec3::new(0.8, 0.0, -0.6), Vec3::Y),
    ];
    for (front, right, top) in ways {
        // This does not have a length of 1, as a script's parameters may not give one either.
        let normal = front * 2.0;
        let source = format!(
            "import distill::sdf::box;
             import distill::space::onto;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {{
                 let q = onto(
                     p, vec3<f32>({:?}, {:?}, {:?}), vec3<f32>({:?}, {:?}, {:?}), {turn:?});
                 return box(q, vec3<f32>({:?}, {:?}, {:?}));
             }}",
            center.x, center.y, center.z, normal.x, normal.y, normal.z, half.x, half.y, half.z,
        );
        let values = run(&grid, &[(&source, &[])]);
        let (sin, cos) = turn.sin_cos();
        let turned = [right * cos + top * sin, top * cos - right * sin, front];
        assert_field(&grid, &values, 1e-4, |_, p| {
            let q = Vec3::from_array(turned.map(|axis| axis.dot(p - center)));
            let past = q.abs() - half;
            Some(past.max(Vec3::ZERO).length() + past.max_element().min(0.0))
        });
    }
}

/// The model itself can be moved, by reading its field at the moved point. A sphere stays the
/// same if it is mirrored, or twisted around its centre. Points that the twist would move out of
/// the grid are skipped, because the field has the value at the edge there.
#[test]
fn the_model_can_be_moved_through_sample_sdf() {
    let grid = grid();
    let values = run(
        &grid,
        &[(
            "import distill::script::sample_sdf;
             import distill::space::{mirror, twist};
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 return sample_sdf(twist(mirror(p, vec3<f32>(1.0, 0.0, 0.0), 0.0), 0.5));
             }",
            &[],
        )],
    );
    let reach = grid.extent().min_element() / 2.0 - grid.voxel_size;
    // The sphere's field is read between voxel centres, so it is interpolated.
    assert_field(&grid, &values, 0.01, |_, p| {
        (p.xz().length() < reach).then(|| sphere(p))
    });
}

/// When the model is cut first and then hollowed, the cut face gets a wall, which closes the
/// floor. The cut field is still an exact distance on the inside, so the floor is as thick as
/// the walls.
#[test]
fn shell_and_plane_match_their_formulas() {
    let grid = grid();
    let values = run(
        &grid,
        &[(
            "import distill::sdf::{shell, plane, op_difference};
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 let flat = op_difference(d, plane(p, vec3<f32>(0.0, 1.0, 0.0), -0.4));
                 return shell(flat, 0.2);
             }",
            &[],
        )],
    );
    assert_field(&grid, &values, 1e-5, |_, p| {
        let flat = sphere(p).max(-(p.y + 0.4));
        Some(flat.max(-flat - 0.2))
    });
    // This is on the axis, just above the cut, inside the floor, which is 0.2 thick.
    let floor = UVec3::new(18, ((-0.3 - grid.min.y) / grid.voxel_size) as u32, 18);
    let value = values[grid.linear_index(floor)];
    assert!(
        value < 0.0,
        "no floor at {}: {value}",
        grid.voxel_center(floor)
    );
}

/// For a point at a distance `r` from the middle of a ball of radius `R`, with the point outside
/// the ball, the mean distance to the ball's points is `r + R * R / (5 * r)`. A blur therefore
/// adds that second part to the field of a sphere.
#[test]
fn blur_averages_the_field_over_a_ball() {
    let grid = grid();
    let values = run(
        &grid,
        &[(
            "import distill::script::{blur, voxel_size};
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return blur(p, 4.0 * voxel_size()); }",
            &[],
        )],
    );
    let n = grid.resolution;
    let radius = 4.0 * grid.voxel_size;
    // Interpolation adds a small error, and the ball is only sampled at some points.
    let tolerance = 0.15 * radius / 5.0;
    assert_field(&grid, &values, tolerance, |voxel, p| {
        let inside = voxel.min_element() >= 5 && (voxel + 5).cmplt(n).all();
        let away = p.length();
        (inside && away > radius).then(|| sphere(p) + radius * radius / (5.0 * away))
    });
}

#[test]
fn fbm_stays_in_range() {
    let grid = grid();
    let values = run(
        &grid,
        &[(
            "import distill::noise::fbm;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return fbm(p * 3.0, 4u); }",
            &[],
        )],
    );
    assert!(values.iter().all(|v| (-1.0..=1.0).contains(v)));
    let mean = values.iter().sum::<f32>() / values.len() as f32;
    let spread =
        (values.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / values.len() as f32).sqrt();
    assert!(spread > 0.05, "noise is nearly flat: spread {spread}");
}

/// Value noise has no jumps. Between points with whole-number coordinates, it is a smoothstep
/// blend of values in [-1, 1], so it changes by at most 3 for each unit along an axis.
#[test]
fn value_noise_is_continuous() {
    let grid = grid();
    let values = run(
        &grid,
        &[(
            "import distill::noise::value_noise;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return value_noise(p * 4.0); }",
            &[],
        )],
    );
    let n = grid.resolution;
    let limit = 3.0 * 4.0 * grid.voxel_size;
    for v in voxels(&grid).filter(|v| v.x + 1 < n.x) {
        let next = UVec3::new(v.x + 1, v.y, v.z);
        let step = (values[grid.linear_index(v)] - values[grid.linear_index(next)]).abs();
        assert!(
            step <= limit * 1.01,
            "noise jumps by {step} after voxel {v} (limit {limit})"
        );
    }
}

/// The examples in the app's `assets/scripts` (`.distill.wesl` files) run with their default
/// values and leave a surface.
#[test]
fn example_scripts_run() {
    let grid = grid();
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/scripts");
    let mut examples: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "wesl"))
        .collect();
    examples.sort();
    assert!(!examples.is_empty(), "no examples in {}", folder.display());

    for path in examples {
        let source = std::fs::read_to_string(&path).unwrap();
        let values = run(&grid, &[(&source, &[])]);
        let name = path.file_name().unwrap().to_string_lossy();
        assert!(
            values.iter().all(|v| v.is_finite()),
            "{name}: non-finite values"
        );
        assert!(
            values.iter().any(|&v| v < 0.0) && values.iter().any(|&v| v > 0.0),
            "{name}: no surface left"
        );
    }
}

/// A script receives its values as they were given. This covers every type, more values than fit
/// in one uniform vector, and one value that is built in. The same pipelines can then run with
/// other values.
#[test]
fn values_reach_the_script() {
    let grid = grid();
    let (device, queue) = gpu();
    let runner = made(StepRunner::new(&device));
    let script = Script::compile(
        "override a: f32 = 0.01; override b: i32 = -2; override c: u32 = 3u;
         override on: bool = false; override e: f32; override half: f32 = 0.5;
         override fixed: f32 = half * 0.1;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return d + a + 0.01 * f32(b) + select(0.0, 0.01 * f32(c), on) + e + fixed;
         }",
    )
    .unwrap_or_else(|e| panic!("{e}"));

    let first = [("e", 0.02), ("half", 0.2)];
    let second = [
        ("e", -0.03),
        ("half", 0.2),
        ("on", 1.0),
        ("b", 4.0),
        ("a", 0.0),
    ];
    let step = build(&device, &runner, &script, &first);
    let values = script.values(&second).unwrap_or_else(|e| panic!("{e}"));
    for (step, added) in [
        (step.with_values(values), 0.04 + 0.03 - 0.03 + 0.02),
        (step, 0.01 - 0.02 + 0.02 + 0.02),
    ] {
        let output = run_step(&device, &queue, &runner, &grid, &step);
        assert_field(&grid, &output, 1e-5, |_, p| Some(sphere(p) + added));
    }
}

/// A length in a real unit comes out in model units, however long those are. This is so for a
/// value with a unit, whether it is loaded or built in, and for a length in the script itself.
/// Unless a length is built in, a step that is already built follows a new model unit.
#[test]
fn lengths_in_real_units_follow_the_model_unit() {
    let grid = grid();
    let (device, queue) = gpu();
    let runner = made(StepRunner::new(&device));
    let functions = ["mm", "cm", "metres", "inches"];
    for (unit, function) in LengthUnit::ALL.into_iter().zip(functions) {
        let symbol = unit.symbol();
        let in_script =
            format!("override a: f32 = 0.0; fn added() -> f32 {{ return {function}(a); }}");
        let loaded =
            format!("@unit({symbol}) override a: f32 = 0.0; fn added() -> f32 {{ return a; }}");
        let built_in = format!(
            "@unit({symbol}) override a: f32 = 0.0; override twice: f32 = 2.0 * a;
             fn added() -> f32 {{ return 0.5 * twice; }}"
        );
        for (added, is_built_in) in [(in_script, false), (loaded, false), (built_in, true)] {
            let script = Script::compile(&format!(
                "import distill::script::{function};
                 {added}
                 fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return d + added(); }}"
            ))
            .unwrap_or_else(|e| panic!("{e}"));
            let step = build(&device, &runner, &script, &[]);
            for on in [ModelUnit::new(5.0, LengthUnit::Centimetres).ok(), None] {
                let length = unit.millimetres() / on.map_or(1.0, ModelUnit::millimetres);
                let given = [("a", f64::from(0.1 / length))];
                let values = script.values_on(on, &given).unwrap();
                let step = match is_built_in {
                    true => made(ScriptStep::new(&device, &runner, &script, values)),
                    false => step.with_values(values),
                };
                let output = run_step(&device, &queue, &runner, &grid, &step);
                assert_field(&grid, &output, 1e-4, |_, p| Some(sphere(p) + 0.1));
            }
        }
    }
}

/// Building a script pops an error scope. Bevy may have pushed one since on another thread, as
/// it does when it compiles a pipeline on a task thread. This is only safe if wgpu keeps a
/// separate stack of scopes for each thread, for which it needs its "std" feature. With a single
/// stack for all threads, the first scope here is no longer on top when it is popped, and wgpu
/// panics.
#[test]
fn error_scopes_on_different_threads_are_apart() {
    let (device, _queue) = gpu();
    let pushed = std::sync::Barrier::new(2);
    let popped = std::sync::Barrier::new(2);
    std::thread::scope(|threads| {
        let ours = device.push_error_scope(wgpu::ErrorFilter::Validation);
        threads.spawn(|| {
            let theirs = device.push_error_scope(wgpu::ErrorFilter::Validation);
            pushed.wait();
            popped.wait();
            assert!(futures_lite::future::block_on(theirs.pop()).is_none());
        });
        pushed.wait();
        // Let the other thread continue even if this pop panics, so that the test fails instead
        // of hanging.
        let ours = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            futures_lite::future::block_on(ours.pop())
        }));
        popped.wait();
        assert!(ours.expect("popping a scope panicked").is_none());
    });
}

/// If a step needs more bricks than its pool holds, it fills the pool but still counts every
/// brick that it wanted, so that the run can be repeated with enough room. It also marks its
/// field as not whole. Such a field is not read back, because the surface may lie in one of the
/// cells without a brick.
#[test]
fn a_step_past_its_pool_counts_the_bricks_it_wanted() {
    let (device, queue) = gpu();
    let grid = grid();
    let input: Vec<f32> = voxels(&grid)
        .map(|v| sphere(grid.voxel_center(v)))
        .collect();
    let input = SparseField::from_dense(&Field::new(grid, &input).unwrap());
    let cells = input.cell_count() as u32;
    let source = SparseSdf::upload(&device, &queue, &input).unwrap();
    let roomy = SparseSdf::new(&device, &grid, cells).unwrap();
    let cramped = SparseSdf::new(&device, &grid, 4).unwrap();
    let runner = made(StepRunner::new(&device));
    let script = compiled(OFFSET);
    let step = build(&device, &runner, &script, &[("amount", 0.1)]);
    let mut encoder = device.create_command_encoder(&Default::default());
    let mut tally = BrickTally::new(&device, 2);
    for output in [&roomy, &cramped] {
        record(
            &device,
            &mut encoder,
            &runner.work(
                &device,
                &step,
                source.banded(Band::SURFACE),
                output.banded(Band::SURFACE),
            ),
        );
        tally.record(&mut encoder, output);
    }
    let counts = tally.finish();
    queue.submit([encoder.finish()]);
    counts.start();
    let [roomy_count, cramped_count] = counts.wait(&device).unwrap()[..] else {
        panic!("two steps");
    };
    let wanted = roomy_count.bricks;
    assert!(wanted > cramped.capacity(), "{wanted} bricks");
    assert_eq!(cramped_count.bricks, wanted);
    assert!(roomy_count.flags.is_whole(), "{:?}", roomy_count.flags);
    assert!(
        cramped_count.flags.overflowed(),
        "{:?}",
        cramped_count.flags
    );
    assert!(!cramped_count.flags.is_whole(), "{:?}", cramped_count.flags);
    assert!(matches!(
        read_sparse(&device, &queue, &cramped),
        Err(ReadbackError::NotWhole)
    ));
    assert!(read_sparse(&device, &queue, &roomy).is_ok());
}

/// A step's own corners show how steep it is. This step is twenty times as steep as a distance,
/// and makes a small ball far from the input's surface. The ball gets its brick. If the step
/// were assumed to be only as steep as a distance, its corners would seem to say that the ball
/// is too far away.
#[test]
fn a_steep_step_gets_bricks_where_its_corners_show_it_steep() {
    let (device, queue) = gpu();
    let grid = grid_around(RADIUS, 64, 4);
    let input: Vec<f32> = voxels(&grid)
        .map(|v| sphere(grid.voxel_center(v)))
        .collect();
    let input = SparseField::from_dense(&Field::new(grid, &input).unwrap());
    // This is a quarter of the way into the cell around the sphere's centre, so that the corners
    // are at different distances from the ball.
    let centre_voxel = ((Vec3::ZERO - grid.voxel_center(UVec3::ZERO)) / grid.voxel_size)
        .round()
        .as_uvec3();
    let voxel = centre_voxel / BRICK * BRICK + BRICK / 4;
    let centre = grid.voxel_center(voxel);
    let radius = 1.5 * grid.voxel_size;
    let source = SparseSdf::upload(&device, &queue, &input).unwrap();
    let output = SparseSdf::new(&device, &grid, input.cell_count() as u32).unwrap();
    let runner = made(StepRunner::new(&device));
    let script = Script::compile(
        "override x: f32; override y: f32; override z: f32; override radius: f32;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return 20.0 * (length(p - vec3<f32>(x, y, z)) - radius);
         }",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let values = [
        ("x", f64::from(centre.x)),
        ("y", f64::from(centre.y)),
        ("z", f64::from(centre.z)),
        ("radius", f64::from(radius)),
    ];
    let step = build(&device, &runner, &script, &values);
    let mut encoder = device.create_command_encoder(&Default::default());
    record(
        &device,
        &mut encoder,
        &runner.work(
            &device,
            &step,
            source.banded(Band::SURFACE),
            output.banded(Band::SURFACE),
        ),
    );
    queue.submit([encoder.finish()]);
    let field = read_sparse(&device, &queue, &output).unwrap();
    let value = Field::sparse(&field).sample(centre);
    let expected = -20.0 * radius;
    assert!(
        (value - expected).abs() <= expected.abs() / 100.0,
        "at the ball's centre: {value}, expected {expected}"
    );
}

/// A tally records each step's count at the time the step is recorded. A step that needed many
/// bricks still counts, even if a later step has written the same field again with fewer.
#[test]
fn a_tally_counts_each_step_though_a_later_one_writes_its_field() {
    let (device, queue) = gpu();
    let grid = grid();
    let input: Vec<f32> = voxels(&grid)
        .map(|v| sphere(grid.voxel_center(v)))
        .collect();
    let input = SparseField::from_dense(&Field::new(grid, &input).unwrap());
    let source = SparseSdf::upload(&device, &queue, &input).unwrap();
    let output = SparseSdf::new(&device, &grid, input.cell_count() as u32).unwrap();
    let runner = made(StepRunner::new(&device));
    let step = |source: &str| {
        let script = compiled(source);
        build(&device, &runner, &script, &[])
    };
    let slabs = step(
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return abs(fract(p.x * 4.0) - 0.5) / 4.0 - 0.01; }",
    );
    let identity = step(UNCHANGED);
    let mut encoder = device.create_command_encoder(&Default::default());
    let mut tally = BrickTally::new(&device, 2);
    record(
        &device,
        &mut encoder,
        &runner.work(
            &device,
            &slabs,
            source.banded(Band::SURFACE),
            output.banded(Band::SURFACE),
        ),
    );
    tally.record(&mut encoder, &output);
    record(
        &device,
        &mut encoder,
        &runner.work(
            &device,
            &identity,
            source.banded(Band::SURFACE),
            output.banded(Band::SURFACE),
        ),
    );
    tally.record(&mut encoder, &output);
    let last = output.record_count(&device, &mut encoder);
    let counts = tally.finish();
    queue.submit([encoder.finish()]);
    counts.start();
    last.start();
    let counts = counts.wait(&device).unwrap();
    let (many, few) = (counts[0].bricks, counts[1].bricks);
    assert!(few < many, "{few} bricks after {many}");
    assert_eq!(last.wait(&device).unwrap(), few);
}
