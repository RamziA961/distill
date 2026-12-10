//! Scripts run on the GPU, from an exact sphere field, checked against what they compute.

use distill_core::{Aabb, SdfGrid};
use distill_gpu::{Script, ScriptStep, read_sdf, sdf_texture_descriptor};
use glam::{UVec3, Vec3};

use super::{gpu, voxels};

const RADIUS: f32 = 1.0;

/// A grid around the unit sphere. 37 is not a multiple of the workgroup size, and its rows
/// need padding on readback.
fn grid() -> SdfGrid {
    SdfGrid::fit(&Aabb::new(Vec3::splat(-RADIUS), Vec3::splat(RADIUS)), 37, 4).unwrap()
}

fn sphere(p: Vec3) -> f32 {
    p.length() - RADIUS
}

/// Fills a texture with the sphere's field, runs `steps` one after another, each reading
/// the texture the last one wrote, and reads the result back.
fn run(grid: &SdfGrid, steps: &[(&str, &[(&str, f64)])]) -> Option<Vec<f32>> {
    let (device, queue) = gpu()?;
    // The test writes the input from the CPU, which the app never does.
    let mut descriptor = sdf_texture_descriptor(grid);
    descriptor.usage |= wgpu::TextureUsages::COPY_DST;
    let textures = [(); 2].map(|()| device.create_texture(&descriptor));
    let views = textures
        .each_ref()
        .map(|t| t.create_view(&Default::default()));

    let input: Vec<f32> = voxels(grid).map(|v| sphere(grid.voxel_center(v))).collect();
    let n = grid.resolution;
    queue.write_texture(
        textures[0].as_image_copy(),
        bytemuck::cast_slice(&input),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(n * 4),
            rows_per_image: Some(n),
        },
        textures[0].size(),
    );

    let mut encoder = device.create_command_encoder(&Default::default());
    for (i, (source, values)) in steps.iter().enumerate() {
        let script = Script::compile(source).unwrap_or_else(|e| panic!("{e}"));
        let step = ScriptStep::new(&device, &script, values).unwrap_or_else(|e| panic!("{e}"));
        step.run(
            &device,
            &mut encoder,
            grid,
            &views[i % 2],
            &views[(i + 1) % 2],
        );
    }
    queue.submit([encoder.finish()]);
    Some(read_sdf(&device, &queue, &textures[steps.len() % 2], grid).unwrap())
}

/// Checks every voxel against `expected`, skipping those it returns `None` for.
fn assert_field(
    grid: &SdfGrid,
    values: &[f32],
    tolerance: f32,
    expected: impl Fn(UVec3, Vec3) -> Option<f32>,
) {
    for voxel in voxels(grid) {
        let p = grid.voxel_center(voxel);
        let Some(expected) = expected(voxel, p) else {
            continue;
        };
        let value = values[grid.linear_index(voxel)];
        assert!(
            (value - expected).abs() <= tolerance,
            "voxel {voxel} at {p}: {value}, expected {expected}"
        );
    }
}

#[test]
fn the_identity_returns_its_input() {
    let grid = grid();
    let Some(values) = run(
        &grid,
        &[("fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }", &[])],
    ) else {
        return;
    };
    assert_field(&grid, &values, 0.0, |_, p| Some(sphere(p)));
}

const OFFSET: &str = "
    override amount: f32 = 0.1;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }
";

#[test]
fn parameters_take_their_values_or_defaults() {
    let grid = grid();
    for (values, amount) in [(&[][..], 0.1), (&[("amount", 0.25)][..], 0.25)] {
        let Some(result) = run(&grid, &[(OFFSET, values)]) else {
            return;
        };
        assert_field(&grid, &result, 1e-6, |_, p| Some(sphere(p) - amount));
    }
}

/// Two steps alternate between the two textures, each reading what the last one wrote.
#[test]
fn steps_chain() {
    let grid = grid();
    let Some(values) = run(
        &grid,
        &[
            (OFFSET, &[("amount", 0.1)]),
            (OFFSET, &[("amount", 0.2)]),
            (
                "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d * 2.0; }",
                &[],
            ),
        ],
    ) else {
        return;
    };
    assert_field(&grid, &values, 1e-6, |_, p| Some((sphere(p) - 0.3) * 2.0));
}

/// `sample_sdf` interpolates linearly between the eight voxel centres around a point.
#[test]
fn sample_sdf_interpolates_between_voxels() {
    let grid = grid();
    let shift = Vec3::new(0.25, -0.1, 0.05);
    let Some(values) = run(
        &grid,
        &[(
            "import distill::script::sample_sdf;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 return sample_sdf(p - vec3<f32>(0.25, -0.1, 0.05));
             }",
            &[],
        )],
    ) else {
        return;
    };
    let input: Vec<f32> = voxels(&grid)
        .map(|v| sphere(grid.voxel_center(v)))
        .collect();
    let last = grid.resolution as i32 - 1;
    let at = |x: i32, y: i32, z: i32| {
        let clamped = glam::IVec3::new(x, y, z).clamp(glam::IVec3::ZERO, glam::IVec3::splat(last));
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

    // Away from the sphere's centre, where its field is close to linear, that is the
    // shifted sphere to within a fraction of a voxel.
    assert_field(&grid, &values, 0.05 * grid.voxel_size, |_, p| {
        let q = p - shift;
        // Between the outermost voxel centres; past them it holds the edge value.
        let half = Vec3::splat(grid.voxel_size / 2.0);
        let bounds = grid.bounds();
        let inside = q.cmpge(bounds.min + half).all() && q.cmple(bounds.max - half).all();
        (q.length() > 0.5 && inside).then(|| sphere(q))
    });
}

/// Outside the grid, `sample_sdf` holds the value of the nearest edge voxel.
#[test]
fn sample_sdf_holds_the_edge_outside_the_grid() {
    let grid = grid();
    let Some(values) = run(
        &grid,
        &[(
            "import distill::script::sample_sdf;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 return sample_sdf(p + vec3<f32>(100.0, 0.0, 0.0));
             }",
            &[],
        )],
    ) else {
        return;
    };
    let last = grid.resolution - 1;
    assert_field(&grid, &values, 1e-6, |voxel, _| {
        Some(sphere(
            grid.voxel_center(UVec3::new(last, voxel.y, voxel.z)),
        ))
    });
}

#[test]
fn the_library_matches_its_formulas() {
    let grid = grid();
    let Some(values) = run(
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
    ) else {
        return;
    };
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

/// Cut, then hollowed: the cut face gets a wall, a closed floor. Inside, the cut field is
/// still an exact distance, so the floor is as thick as the walls.
#[test]
fn shell_and_plane_match_their_formulas() {
    let grid = grid();
    let Some(values) = run(
        &grid,
        &[(
            "import distill::sdf::{shell, plane, op_difference};
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 let flat = op_difference(d, plane(p, vec3<f32>(0.0, 1.0, 0.0), -0.4));
                 return shell(flat, 0.2);
             }",
            &[],
        )],
    ) else {
        return;
    };
    assert_field(&grid, &values, 1e-5, |_, p| {
        let flat = sphere(p).max(-(p.y + 0.4));
        Some(flat.max(-flat - 0.2))
    });
    // On the axis, just above the cut: inside the floor, which is 0.2 thick.
    let floor = UVec3::new(18, ((-0.3 - grid.min.y) / grid.voxel_size) as u32, 18);
    let value = values[grid.linear_index(floor)];
    assert!(
        value < 0.0,
        "no floor at {}: {value}",
        grid.voxel_center(floor)
    );
}

/// Two voxels away along an axis is another voxel's centre, where the field is read as
/// stored, so the blur is the mean of seven stored values away from the grid's edge.
#[test]
fn blur_averages_the_field_around_a_point() {
    let grid = grid();
    let Some(values) = run(
        &grid,
        &[(
            "import distill::script::{blur, voxel_size};
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return blur(p, 2.0 * voxel_size()); }",
            &[],
        )],
    ) else {
        return;
    };
    let n = grid.resolution;
    let step = 2.0 * grid.voxel_size;
    assert_field(&grid, &values, 1e-5, |voxel, p| {
        if voxel.min_element() < 2 || voxel.max_element() + 2 >= n {
            return None;
        }
        let around = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
        let sum = sphere(p) + around.iter().map(|a| sphere(p + *a * step)).sum::<f32>();
        Some(sum / 7.0)
    });
}

#[test]
fn fbm_stays_in_range() {
    let grid = grid();
    let Some(values) = run(
        &grid,
        &[(
            "import distill::noise::fbm;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return fbm(p * 3.0, 4u); }",
            &[],
        )],
    ) else {
        return;
    };
    assert!(values.iter().all(|v| (-1.0..=1.0).contains(v)));
    let mean = values.iter().sum::<f32>() / values.len() as f32;
    let spread =
        (values.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / values.len() as f32).sqrt();
    assert!(spread > 0.05, "noise is nearly flat: spread {spread}");
}

/// Value noise has no jumps: between lattice points it is a smoothstep blend of values in
/// [-1, 1], so it changes by at most 3 per unit along an axis.
#[test]
fn value_noise_is_continuous() {
    let grid = grid();
    let Some(values) = run(
        &grid,
        &[(
            "import distill::noise::value_noise;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return value_noise(p * 4.0); }",
            &[],
        )],
    ) else {
        return;
    };
    let n = grid.resolution;
    let limit = 3.0 * 4.0 * grid.voxel_size;
    for v in voxels(&grid).filter(|v| v.x + 1 < n) {
        let next = UVec3::new(v.x + 1, v.y, v.z);
        let step = (values[grid.linear_index(v)] - values[grid.linear_index(next)]).abs();
        assert!(
            step <= limit * 1.01,
            "noise jumps by {step} after voxel {v} (limit {limit})"
        );
    }
}

/// The examples in the app's `assets/scripts` (`.distill.wesl` files) run with their
/// defaults and leave a surface.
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
        let Some(values) = run(&grid, &[(&source, &[])]) else {
            return;
        };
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

/// Values wgpu would refuse are refused before the pipeline is built.
#[test]
fn bad_values_are_refused() {
    let Some((device, _queue)) = gpu() else {
        return;
    };
    let script = Script::compile(
        "override count: u32 = 1u;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return d * f32(count); }",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    for value in [-1.0, 2.5] {
        let error = ScriptStep::new(&device, &script, &[("count", value)])
            .err()
            .unwrap_or_else(|| panic!("count = {value} was accepted"));
        assert!(
            matches!(error, distill_gpu::ScriptError::InvalidValue { .. }),
            "{error}"
        );
    }
}

/// Building a script pops an error scope while Bevy may have pushed one since, on another
/// thread, as it does while compiling a pipeline on a task thread. That is sound only if
/// wgpu keeps a stack of scopes per thread, which takes its "std" feature: with one stack
/// for every thread, the first scope here is no longer on top when it is popped, and wgpu
/// panics.
#[test]
fn error_scopes_on_different_threads_are_apart() {
    let Some((device, _queue)) = gpu() else {
        return;
    };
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
        // Let the other thread go on even if this pop panics, so the test fails, not hangs.
        let ours = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            futures_lite::future::block_on(ours.pop())
        }));
        popped.wait();
        assert!(ours.expect("popping a scope panicked").is_none());
    });
}
