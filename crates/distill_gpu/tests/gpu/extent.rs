//! A rough look at a pipeline's result over a large grid: a mesh voxelized at its cells'
//! corners alone, steps run at corners alone, and where the result reaches found from
//! them.

use distill_core::{Aabb, Bvh, SdfGrid};
use distill_gpu::{
    CornerExtent, ExtentCheck, Script, ScriptStep, SparseSdf, StepRunner, Voxelizer,
};
use glam::{Quat, Vec3};

use super::{gpu, voxelize::cube};

/// A cube's centre and half its side.
const CENTER: Vec3 = Vec3::new(0.3, 0.0, -0.2);
const HALF: f32 = 0.5;

/// A grid much larger than the cube, as a rough look's is: cells about 0.19 a side.
fn grid() -> SdfGrid {
    SdfGrid::fit(&Aabb::new(Vec3::splat(-3.0), Vec3::splat(3.0)), 256, 0).unwrap()
}

/// Where the result of `scripts`, run at corners from the cube voxelized at corners, reaches.
fn extent(scripts: &[&str]) -> (CornerExtent, SdfGrid) {
    let (device, queue) = gpu();
    let grid = grid();
    let bvh = Bvh::build(&cube(CENTER, HALF, Quat::IDENTITY), 4).unwrap();
    let voxelizer = Voxelizer::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let runner = StepRunner::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let check = ExtentCheck::new(&device).unwrap_or_else(|e| panic!("{e}"));

    let mut encoder = device.create_command_encoder(&Default::default());
    let mut field = voxelizer.voxelize_corners(&device, &mut encoder, &bvh, &grid);
    let mut steps = Vec::new();
    for source in scripts {
        let script = Script::compile(source).unwrap_or_else(|e| panic!("{e}"));
        let step =
            ScriptStep::new(&device, &runner, &script, &[]).unwrap_or_else(|e| panic!("{e}"));
        let output = SparseSdf::new(&device, &grid, 0).unwrap();
        runner.run_corners(&device, &mut encoder, &step, &field, &output);
        // Kept till the encoder is submitted.
        steps.push((step, std::mem::replace(&mut field, output)));
    }
    let probe = check.record(&device, &mut encoder, &field);
    queue.submit([encoder.finish()]);
    probe.start();
    (probe.wait(&device).unwrap(), grid)
}

/// Whether `inner` lies within `outer`, give or take `slack` on every side.
fn within(inner: &Aabb, outer: &Aabb, slack: f32) -> bool {
    (inner.min - outer.min).min_element() >= -slack
        && (outer.max - inner.max).min_element() >= -slack
}

fn cube_bounds(center: Vec3, half: f32) -> Aabb {
    Aabb::new(center - half, center + half)
}

/// The mesh alone: its corners inside lie within it, a cell short of it at most, and the
/// corners near it, grown, hold it.
#[test]
fn a_mesh_seen_at_its_corners_is_boxed() {
    let (extent, grid) = extent(&[]);
    let cell = 8.0 * grid.voxel_size;
    let cube = cube_bounds(CENTER, HALF);
    let solid = extent.solid_bounds(&grid).expect("corners inside the cube");
    assert!(within(&solid, &cube, 0.0), "{solid:?} past {cube:?}");
    assert!(within(&cube, &solid, cell), "{solid:?} short of {cube:?}");
    let near = extent.near_bounds(&grid).unwrap();
    assert!(within(&cube, &near, 0.0), "{near:?} short of {cube:?}");
    assert!(
        within(&near, &cube, 2.0 * cell),
        "{near:?} far past {cube:?}"
    );
    assert!((0..6).all(|face| !extent.touches(face)), "{extent:?}");
}

/// Steps that grow and move the solid without declaring how far move its extent with it:
/// the rough look finds where the result is, which no reach told it.
#[test]
fn steps_run_at_corners_move_the_extent() {
    let (extent, grid) = extent(&[
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.4; }",
        "import distill::script::sample_sdf;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return sample_sdf(p - vec3<f32>(0.0, 1.5, 0.0)); }",
    ]);
    let cell = 8.0 * grid.voxel_size;
    // The grown cube's rounded corners lie inside its box; its faces reach the box.
    let moved = cube_bounds(CENTER + Vec3::Y * 1.5, HALF + 0.4);
    let solid = extent.solid_bounds(&grid).unwrap();
    assert!(within(&solid, &moved, 0.0), "{solid:?} past {moved:?}");
    assert!(within(&moved, &solid, cell), "{solid:?} short of {moved:?}");
    let near = extent.near_bounds(&grid).unwrap();
    assert!(within(&moved, &near, 0.0), "{near:?} short of {moved:?}");
    assert!((0..6).all(|face| !extent.touches(face)), "{extent:?}");
}

/// A solid that runs on past the grid, as a ground plane does, touches the faces it
/// crosses, and only those.
#[test]
fn a_solid_past_the_grid_touches_its_faces() {
    let (extent, _) =
        extent(&["fn sdf(p: vec3<f32>, d: f32) -> f32 { return min(d, p.y + 2.0); }"]);
    let touched: Vec<_> = (0..6).filter(|&face| extent.touches(face)).collect();
    // All but +y: the plane fills the bottom of the grid.
    assert_eq!(touched, [0, 1, 2, 4, 5], "{extent:?}");
}

/// A field with nothing inside gives no box, and nothing near.
#[test]
fn nothing_inside_gives_no_box() {
    let (extent, _) = extent(&["fn sdf(p: vec3<f32>, d: f32) -> f32 { return 10.0; }"]);
    assert_eq!((extent.solid, extent.near), (None, None), "{extent:?}");
    assert!(
        extent.lowest.iter().all(|&lowest| lowest > 9.0),
        "{extent:?}"
    );
}
