//! Tests the rough look at a pipeline's result over a large grid. A mesh is voxelized only at
//! the corners of the cells, the steps run only at the corners, and this shows how far the
//! result reaches.

use distill_core::{Aabb, Bvh, SdfGrid};
use distill_gpu::{
    Band, CornerExtent, ExtentCheck, LookStep, Script, SparseSdf, StepRunner, Voxelizer,
};
use glam::{Quat, Vec3};

use super::{gpu, record, voxelize::cube};

/// The cube's centre, and half the length of its side.
const CENTER: Vec3 = Vec3::new(0.3, 0.0, -0.2);
const HALF: f32 = 0.5;

/// A grid much larger than the cube, as it is for a rough look, with cells about 0.19 wide.
fn grid() -> SdfGrid {
    SdfGrid::fit(&Aabb::new(Vec3::splat(-3.0), Vec3::splat(3.0)), 256, 0).unwrap()
}

/// How far the result of `scripts` reaches. They run at the corners only, on a cube that was
/// voxelized at the corners only.
fn extent(scripts: &[&str]) -> (CornerExtent, SdfGrid) {
    let (device, queue) = gpu();
    let grid = grid();
    let bvh = Bvh::build(&cube(CENTER, HALF, Quat::IDENTITY), 4).unwrap();
    let voxelizer = Voxelizer::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let runner = StepRunner::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let check = ExtentCheck::new(&device).unwrap_or_else(|e| panic!("{e}"));

    let mut encoder = device.create_command_encoder(&Default::default());
    let mut field = voxelizer.voxelize_corners(&device, &mut encoder, &bvh, &grid, Band::SURFACE);
    for source in scripts {
        let script = Script::compile(source).unwrap_or_else(|e| panic!("{e}"));
        let step = script
            .values(&[])
            .and_then(|values| LookStep::new(&device, &runner, &script, values).unless_refused())
            .unwrap_or_else(|e| panic!("{e}"));
        let output = SparseSdf::new(&device, &grid, 0).unwrap();
        record(
            &device,
            &mut encoder,
            &runner.corners_work(&device, &step, &field, output.banded(Band::SURFACE), 0.01),
        );
        field = output;
    }
    let probe = check.record(&device, &mut encoder, &field);
    queue.submit([encoder.finish()]);
    probe.start();
    (probe.wait(&device).unwrap(), grid)
}

/// Whether `inner` lies within `outer`, allowing for `slack` on every side.
fn within(inner: &Aabb, outer: &Aabb, slack: f32) -> bool {
    (inner.min - outer.min).min_element() >= -slack
        && (outer.max - inner.max).min_element() >= -slack
}

fn cube_bounds(center: Vec3, half: f32) -> Aabb {
    Aabb::new(center - half, center + half)
}

/// The most that a crossing can move because the corners' values are rounded to half floats.
const SLACK: f32 = 1e-3;

/// For the mesh alone, the flat faces are found where they are, except for rounding.
#[test]
fn a_mesh_seen_at_its_corners_is_boxed() {
    let (extent, _) = extent(&[]);
    let cube = cube_bounds(CENTER, HALF);
    let solid = extent.solid.expect("corners inside the cube");
    assert!(within(&solid, &cube, SLACK), "{solid:?} past {cube:?}");
    assert!(within(&cube, &solid, SLACK), "{solid:?} short of {cube:?}");
    assert!((0..6).all(|face| !extent.touches(face)), "{extent:?}");
}

/// If steps grow and move the solid, the extent changes with it. The steps do not declare how
/// far they reach; the rough look finds it by itself.
#[test]
fn steps_run_at_corners_move_the_extent() {
    let (extent, grid) = extent(&[
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.4; }",
        "import distill::script::sample_sdf;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return sample_sdf(p - vec3<f32>(0.0, 1.5, 0.0)); }",
    ]);
    // The faces of the grown cube reach its box, where they are flat. Its edges are rounded.
    let moved = cube_bounds(CENTER + Vec3::Y * 1.5, HALF + 0.4);
    let solid = extent.solid.unwrap();
    // The step that moves the cube reads it interpolated between corners, so this is only right
    // to about a voxel.
    let voxel = grid.voxel_size;
    assert!(within(&solid, &moved, voxel), "{solid:?} past {moved:?}");
    assert!(
        within(&moved, &solid, voxel),
        "{solid:?} short of {moved:?}"
    );
    assert!((0..6).all(|face| !extent.touches(face)), "{extent:?}");
}

/// A sphere bulges out a little between the edges that its surface crosses. The bulge is about
/// the square of a cell's width, divided by four times the radius.
#[test]
fn a_curved_surface_is_found_nearly_where_it_is() {
    let (extent, grid) =
        extent(&["fn sdf(p: vec3<f32>, d: f32) -> f32 { return length(p) - 1.3; }"]);
    let sphere = Aabb::new(Vec3::splat(-1.3), Vec3::splat(1.3));
    let solid = extent.solid.unwrap();
    let cell = 8.0 * grid.voxel_size;
    assert!(within(&solid, &sphere, SLACK), "{solid:?} past {sphere:?}");
    assert!(
        within(&sphere, &solid, cell * cell / 1.3),
        "{solid:?} short of {sphere:?}"
    );
}

/// A solid that continues past the grid, like a ground plane, touches the faces that it crosses,
/// and no others.
#[test]
fn a_solid_past_the_grid_touches_its_faces() {
    let (extent, _) =
        extent(&["fn sdf(p: vec3<f32>, d: f32) -> f32 { return min(d, p.y + 2.0); }"]);
    let touched: Vec<_> = (0..6).filter(|&face| extent.touches(face)).collect();
    // These are all faces except +y, because the plane fills the bottom of the grid.
    assert_eq!(touched, [0, 1, 2, 4, 5], "{extent:?}");
}

/// If nothing is inside, the field has no box, and nothing is near a surface.
#[test]
fn nothing_inside_gives_no_box() {
    let (extent, _) = extent(&["fn sdf(p: vec3<f32>, d: f32) -> f32 { return 10.0; }"]);
    assert_eq!(extent.solid, None, "{extent:?}");
    assert!(
        extent.lowest.iter().all(|&lowest| lowest > 9.0),
        "{extent:?}"
    );
}

/// A rod so thin that no corner is inside it is not in the solid's box. It is in the box of the
/// corners near a surface.
#[test]
fn a_part_between_the_corners_is_in_the_box_near_a_surface() {
    let (extent, grid) = extent(&["import distill::sdf::capsule;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return min(d, capsule(p, vec3<f32>(0.3, 0.0, -0.2), vec3<f32>(0.3, 2.0, -0.2), 0.01));
         }"]);
    let (solid, near) = (extent.solid.unwrap(), extent.near.unwrap());
    assert!(solid.max.y < 1.0, "{solid:?}");
    assert!(near.max.y >= 2.01, "{near:?}");
    let cell = 8.0 * grid.voxel_size;
    assert!(near.max.y < 2.01 + 2.0 * cell, "{near:?}");
    assert!(within(&cube_bounds(CENTER, HALF), &near, 0.0), "{near:?}");
}
