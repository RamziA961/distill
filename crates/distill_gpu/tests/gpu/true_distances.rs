//! Distances measured again from the surface of fields a step has distorted, checked against
//! the distance to points spread closely over the same surface.

use distill_core::{Aabb, Field, SdfGrid, SparseField};
use distill_gpu::{
    Band, BlankFields, Building, ExtentCheck, LookStep, Script, ScriptStep, ScriptValues,
    SparseSdf, StepRunner, TrueDistances, read_sparse,
};
use glam::{UVec3, Vec3};

use super::{gpu, record, voxels};

/// A grid of `resolution` voxels along the box from -1.5 to 1.5, and room about it.
fn grid(resolution: u32) -> SdfGrid {
    let bounds = Aabb::new(Vec3::splat(-1.5), Vec3::splat(1.5));
    SdfGrid::fit(&bounds, resolution, 4).unwrap()
}

/// The GPU, and what these tests run on it.
struct Setup {
    device: wgpu::Device,
    queue: wgpu::Queue,
    runner: StepRunner,
    true_distances: TrueDistances,
    blanks: BlankFields,
}

impl Setup {
    fn new() -> Self {
        let (device, queue) = gpu();
        let runner = StepRunner::new(&device).unwrap_or_else(|e| panic!("{e}"));
        let true_distances = TrueDistances::new(&device, &runner).unwrap_or_else(|e| panic!("{e}"));
        let blanks = BlankFields::new(&device).unwrap_or_else(|e| panic!("{e}"));
        Self {
            device,
            queue,
            runner,
            true_distances,
            blanks,
        }
    }

    /// `script` built with its defaults by `build`, to run or to take a rough look at.
    fn step<T>(
        &self,
        build: impl FnOnce(&wgpu::Device, &StepRunner, &Script, ScriptValues) -> Building<T>,
        script: &str,
    ) -> T {
        let script = Script::compile(script).unwrap_or_else(|e| panic!("{e}"));
        let values = script.values(&[]).unwrap_or_else(|e| panic!("{e}"));
        build(&self.device, &self.runner, &script, values)
            .unless_refused()
            .unwrap_or_else(|e| panic!("{e}"))
    }
}

/// The field `script` gives on `grid`, held as far from its surface as a surface needs, then
/// its distances measured again, held in `band`.
fn measured_again(grid: &SdfGrid, script: &str, band: Band) -> [SparseField; 2] {
    let setup = Setup::new();
    let Setup {
        device,
        queue,
        runner,
        true_distances,
        blanks,
    } = &setup;
    let step = setup.step(ScriptStep::new, script);

    let mut encoder = device.create_command_encoder(&Default::default());
    let blank = blanks.record(device, &mut encoder, grid, 10.0);
    // Room for a brick in every cell, so neither runs out.
    let cells = grid.resolution.map(|n| n.div_ceil(distill_core::BRICK));
    let field = || SparseSdf::new(device, grid, cells.element_product()).unwrap();
    let (distorted, output) = (field(), field());
    let input = distorted.banded(Band::SURFACE);
    let blank = blank.banded(Band::EVERYWHERE);
    record(
        device,
        &mut encoder,
        &runner.work(device, &step, blank, input),
    );
    record(
        device,
        &mut encoder,
        &true_distances.work(device, runner, input, output.banded(band)),
    );
    queue.submit([encoder.finish()]);
    [&distorted, &output].map(|field| read_sparse(device, queue, field).unwrap())
}

/// Points about `spacing` apart on the unit sphere, each moved by `place`.
fn points(spacing: f32, place: impl Fn(Vec3) -> Vec3) -> Vec<Vec3> {
    let count = (4.0 * std::f32::consts::PI / (spacing * spacing)) as usize;
    let golden = std::f32::consts::PI * (3.0 - 5.0_f32.sqrt());
    (0..count)
        .map(|i| {
            let y = 1.0 - 2.0 * (i as f32 + 0.5) / count as f32;
            let (sin, cos) = (i as f32 * golden).sin_cos();
            let across = (1.0 - y * y).sqrt();
            place(Vec3::new(across * cos, y, across * sin))
        })
        .collect()
}

/// How far from the truth, in voxels, `field` is at voxels up to `deep` voxels from
/// `surface`, a sample of them: the most of the nearest 99 in 100, and of all.
fn errors(field: &SparseField, surface: &[Vec3], deep: f32) -> (f32, f32) {
    let grid = field.grid();
    let field = Field::sparse(field);
    let mut errors: Vec<f32> = voxels(&grid)
        .step_by(grid.voxel_count() / 4000 + 1)
        .filter_map(|voxel| {
            let p = grid.voxel_center(voxel);
            let nearest = surface.iter().map(|q| p.distance_squared(*q));
            let truth = nearest.fold(f32::MAX, f32::min).sqrt();
            let value = field.at(voxel);
            (truth <= deep * grid.voxel_size).then(|| (value.abs() - truth).abs() / grid.voxel_size)
        })
        .collect();
    assert!(errors.len() > 200, "only {} voxels to check", errors.len());
    errors.sort_by(f32::total_cmp);
    (errors[errors.len() * 99 / 100], errors[errors.len() - 1])
}

/// Checks that both sides of the surface are as they were at every voxel.
fn assert_same_solid([before, after]: &[SparseField; 2]) {
    let (before, after) = (Field::sparse(before), Field::sparse(after));
    for voxel in voxels(&before.grid) {
        let (before, after) = (before.at(voxel), after.at(voxel));
        assert!(
            (before < 0.0) == (after < 0.0) || before.abs() < 1e-3,
            "voxel {voxel} was {before}, now {after}"
        );
    }
}

const WIDE: Band = Band {
    inside: 10.0,
    outside: 10.0,
};

/// Checks `script`'s field, whose surface is the unit sphere moved by `place`, before and
/// after: far off at first, then nearly right as deep as its band goes.
fn check(script: &str, place: impl Fn(Vec3) -> Vec3) {
    let grid = grid(64);
    let fields = measured_again(&grid, script, WIDE);
    let surface = points(0.3 * grid.voxel_size, place);
    let (before, _) = errors(&fields[0], &surface, 9.0);
    let (most, worst) = errors(&fields[1], &surface, 9.0);
    eprintln!("before {before}, after {most}, worst {worst} voxels");
    assert!(before > 1.0, "was not distorted: {before} voxels off");
    assert!(most < 0.2, "{most} voxels off");
    assert!(worst < 1.0, "{worst} voxels off at worst");
    assert_same_solid(&fields);
}

#[test]
fn a_field_too_shallow_is_made_a_distance() {
    let script = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return 0.5 * (length(p) - 1.0); }";
    check(script, |p| p);
}

#[test]
fn a_field_too_steep_is_made_a_distance() {
    let script = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return 3.0 * (length(p) - 1.0); }";
    check(script, |p| p);
}

#[test]
fn a_stretched_ball_is_made_a_distance() {
    let script = "import distill::sdf::ellipsoid;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return ellipsoid(p, vec3<f32>(1.4, 0.5, 0.9)); }";
    check(script, |p| p * Vec3::new(1.4, 0.5, 0.9));
}

#[test]
fn a_rippled_ball_is_made_a_distance() {
    let script = "fn sdf(p: vec3<f32>, d: f32) -> f32 {
        let u = normalize(p + vec3<f32>(0.0, 1e-6, 0.0));
        return length(p) - 1.0 - 0.13 * sin(6.0 * u.x) * sin(6.0 * u.y) * sin(6.0 * u.z);
    }";
    let ripple = |u: Vec3| 0.13 * (6.0 * u.x).sin() * (6.0 * u.y).sin() * (6.0 * u.z).sin();
    check(script, |u| u * (1.0 + ripple(u)));
}

/// A true distance comes back as it was, but about sharp edges, which the voxels
/// themselves round off.
#[test]
fn a_true_distance_is_kept() {
    let script = "import distill::sdf::box;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return box(p, vec3<f32>(0.9, 0.6, 0.7)); }";
    let sides = Vec3::new(0.9, 0.6, 0.7);
    let grid = grid(64);
    let fields = measured_again(&grid, script, Band::SURFACE);
    let [before, after] = fields.each_ref().map(Field::sparse);
    let (mut face, mut edge) = (0.0_f32, 0.0_f32);
    for voxel in voxels(&grid) {
        let (before, after) = (before.at(voxel), after.at(voxel));
        if before.abs() >= 3.0 * grid.voxel_size {
            continue;
        }
        let moved = (before - after).abs() / grid.voxel_size;
        // How far past each pair of faces it is: over one face alone, or near an edge.
        let past = (grid.voxel_center(voxel).abs() - sides) / grid.voxel_size;
        let beside = past.to_array().into_iter().filter(|past| *past > -4.0);
        if beside.count() == 1 {
            face = face.max(moved);
        } else {
            edge = edge.max(moved);
        }
    }
    eprintln!("moved {face} voxels at faces, {edge} at edges");
    assert!(face < 0.02, "{face} voxels moved at a face");
    assert!(edge < 0.75, "{edge} voxels moved at an edge");
    assert_same_solid(&fields);
}

/// Parts a voxel or two thick, sharp tips and all, stay smooth: beside the surface no value
/// jumps from its neighbour's by much more than the voxel between them, so the preview can
/// trust them, however steep the field they come from.
#[test]
fn thin_and_sharp_parts_do_not_jump() {
    let grid = grid(64);
    let thin = 0.75 * grid.voxel_size;
    let shapes = [
        ("sheet", format!("box(q, vec3<f32>(1.0, {thin:?}, 1.0))")),
        (
            "rod",
            format!("length(q - vec3<f32>(clamp(q.x, -1.0, 1.0), 0.0, 0.0)) - {thin:?}"),
        ),
        (
            "cone",
            "max(length(q.yz) * 0.97 - (1.0 - q.x) * 0.24, -1.0 - q.x)".to_string(),
        ),
    ];
    let steepened = shapes.iter().flat_map(|shape| [(shape, 1.0), (shape, 6.0)]);
    for ((name, shape), steepness) in steepened {
        let script = format!(
            "import distill::sdf::box;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {{
                 let r = vec3<f32>(0.8 * p.x - 0.6 * p.y, 0.6 * p.x + 0.8 * p.y, p.z);
                 let q = vec3<f32>(r.x, 0.8 * r.y - 0.6 * r.z, 0.6 * r.y + 0.8 * r.z);
                 return {steepness:?} * ({shape});
             }}"
        );
        let fields = measured_again(&grid, &script, Band::SURFACE);
        let jumps = fields
            .each_ref()
            .map(|field| largest_jump(&Field::sparse(field)));
        eprintln!("{name}, {steepness} times too steep: jumps {jumps:?} voxels");
        assert!(jumps[1] < 1.3, "{name}: {} voxels", jumps[1]);
        assert_same_solid(&fields);
    }
}

/// Deep in a solid, a field that comes within a voxel of zero without reaching it has no
/// surface there.
#[test]
fn a_field_that_only_comes_near_zero_has_no_surface_there() {
    let grid = grid(64);
    let voxel = grid.voxel_size;
    let middle = grid.resolution / 2;
    let lowest = grid.voxel_center(middle);
    // Round at its lowest, a tenth of a voxel from zero, so its slope alone puts zero close by.
    let script = format!(
        "fn sdf(p: vec3<f32>, d: f32) -> f32 {{
             let away = distance(p, vec3<f32>({:?}, {:?}, {:?})) / {voxel:?};
             return max(length(p) - 1.0, -{voxel:?} * (0.1 + 0.25 * away * away));
         }}",
        lowest.x, lowest.y, lowest.z
    );
    let [_, after] = measured_again(&grid, &script, WIDE);
    let after = Field::sparse(&after);
    for near in voxels(&grid).filter(|near| near.as_vec3().distance(middle.as_vec3()) < 3.0) {
        let value = after.at(near);
        assert!(value < -0.8, "{value} at {near}");
    }
}

/// Recorded a few items at a time, each in a submission of its own, a step gives what it
/// does all at once: a script finer than its cells, whose bricks come in several rounds,
/// and distances measured again.
#[test]
fn a_step_in_parts_is_the_step_all_at_once() {
    let grid = grid(96);
    let setup = Setup::new();
    let Setup {
        device,
        queue,
        runner,
        true_distances,
        blanks,
    } = &setup;
    let step = |script: &str| setup.step(ScriptStep::new, script);
    let bumps = step(
        "fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return length(p) - 1.0 + 0.1 * sin(40.0 * p.x) * sin(40.0 * p.y) * sin(40.0 * p.z);
         }",
    );
    let ball = step("fn sdf(p: vec3<f32>, d: f32) -> f32 { return 0.5 * (length(p) - 1.0); }");
    let run = |items: u32| {
        let mut encoder = device.create_command_encoder(&Default::default());
        let blank = blanks.record(device, &mut encoder, &grid, 10.0);
        queue.submit([encoder.finish()]);
        let [bumpy, shallow, measured] =
            std::array::from_fn(|_| SparseSdf::new(device, &grid, 13_u32.pow(3)).unwrap());
        let blank = blank.banded(Band::EVERYWHERE);
        let input = shallow.banded(Band::SURFACE);
        let works = [
            runner.work(device, &bumps, blank, bumpy.banded(Band::SURFACE)),
            runner.work(device, &ball, blank, input),
            true_distances.work(device, runner, input, measured.banded(WIDE)),
        ];
        for work in works {
            for first in (0..work.items()).step_by(items as usize) {
                let part = first..first.saturating_add(items).min(work.items());
                let mut encoder = device.create_command_encoder(&Default::default());
                work.record_part(device, &mut encoder, part);
                queue.submit([encoder.finish()]);
            }
        }
        [&bumpy, &measured].map(|field| read_sparse(device, queue, field).unwrap())
    };
    let (whole, parts) = (run(u32::MAX), run(101));
    // Bricks lie in the pool in any order, and sampling rounds by where they lie, so
    // measuring again gives the same only to within that.
    for (index, allowed) in [0.0, 0.05 * grid.voxel_size].into_iter().enumerate() {
        assert!(whole[index].brick_count() > 300);
        assert_eq!(whole[index].brick_count(), parts[index].brick_count());
        let (whole, parts) = (Field::sparse(&whole[index]), Field::sparse(&parts[index]));
        for voxel in voxels(&grid) {
            let off = (whole.at(voxel) - parts.at(voxel)).abs();
            assert!(off <= allowed, "{off} at {voxel}");
        }
    }
}

/// Held at corners alone, a field too steep or too shallow measured again reaches as far
/// once grown as a true distance would, to within a small part of a cell.
#[test]
fn a_rough_look_sees_how_far_true_distances_reach() {
    let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-3.0), Vec3::splat(3.0)), 256, 0).unwrap();
    let setup = Setup::new();
    let Setup {
        device,
        queue,
        runner,
        true_distances,
        blanks,
    } = &setup;
    let check = ExtentCheck::new(device).unwrap_or_else(|e| panic!("{e}"));
    let look = |script: &str| setup.step(LookStep::new, script);
    let grow = look("fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.6; }");
    for steepness in [0.05, 0.5, 1.0, 5.0] {
        let ball = look(&format!(
            "fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return {steepness:?} * (length(p) - 1.0); }}"
        ));
        let mut encoder = device.create_command_encoder(&Default::default());
        let blank = blanks.record(device, &mut encoder, &grid, 10.0);
        let [distorted, measured, grown] =
            std::array::from_fn(|_| SparseSdf::new(device, &grid, 0).unwrap());
        record(
            device,
            &mut encoder,
            &runner.corners_work(device, &ball, &blank, distorted.banded(Band::SURFACE), 0.0),
        );
        record(
            device,
            &mut encoder,
            &true_distances.corners_work(
                device,
                runner,
                &distorted,
                measured.banded(Band::SURFACE),
            ),
        );
        record(
            device,
            &mut encoder,
            &runner.corners_work(device, &grow, &measured, grown.banded(Band::SURFACE), 0.0),
        );
        let probe = check.record(device, &mut encoder, &grown);
        queue.submit([encoder.finish()]);
        probe.start();
        let solid = probe.wait(device).unwrap().solid.unwrap();
        eprintln!("{steepness}: reaches {solid:?}");
        let off = (solid.max - 1.6).abs().max((solid.min + 1.6).abs());
        assert!(off.max_element() < 0.05, "{steepness}: {solid:?}");
    }
}

/// The most a value beside the surface differs from a neighbour's along an axis, in voxels.
fn largest_jump(field: &Field) -> f32 {
    let grid = field.grid;
    let mut largest = 0.0_f32;
    for voxel in voxels(&grid) {
        let value = field.at(voxel);
        let near: Vec<f32> = UVec3::AXES
            .into_iter()
            .flat_map(|axis| [voxel.checked_add(axis), voxel.checked_sub(axis)])
            .flatten()
            .filter(|near| near.cmplt(grid.resolution).all())
            .map(|near| field.at(near))
            .collect();
        if near.iter().any(|near| (*near < 0.0) != (value < 0.0)) {
            let jumps = near
                .iter()
                .map(|near| (near - value).abs() / grid.voxel_size);
            largest = jumps.fold(largest, f32::max);
        }
    }
    largest
}

/// With no surface to measure from, a field is passed through.
#[test]
fn a_field_with_no_surface_is_kept() {
    let script = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return 2.0; }";
    let [before, after] = measured_again(&grid(40), script, Band::SURFACE);
    assert_eq!(before.coarse(), after.coarse());
    assert_eq!(after.brick_count(), 0);
}
