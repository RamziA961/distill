//! Finding how steep a field is.

use distill_core::{Aabb, SdfGrid};
use distill_gpu::{SteepnessCheck, sdf_texture_descriptor};
use glam::Vec3;

use super::{gpu, voxels, write_sdf};

/// A grid around a ball of radius 1 at the origin. 37 is not a multiple of the workgroup
/// size.
fn grid() -> SdfGrid {
    SdfGrid::fit(&Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)), 37, 4).unwrap()
}

/// How steep each of `fields` is, sampled on `grid`.
fn steepness(grid: &SdfGrid, fields: &[&dyn Fn(Vec3) -> f32]) -> Vec<f32> {
    let (device, queue) = gpu();
    let textures: Vec<wgpu::Texture> = fields
        .iter()
        .map(|field| {
            let mut descriptor = sdf_texture_descriptor(grid);
            descriptor.usage |= wgpu::TextureUsages::COPY_DST;
            let texture = device.create_texture(&descriptor);
            let values: Vec<f32> = voxels(grid).map(|v| field(grid.voxel_center(v))).collect();
            write_sdf(&queue, &texture, grid, &values);
            texture
        })
        .collect();
    let views: Vec<wgpu::TextureView> = textures
        .iter()
        .map(|t| t.create_view(&Default::default()))
        .collect();
    let views: Vec<&wgpu::TextureView> = views.iter().collect();

    let check = SteepnessCheck::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let mut encoder = device.create_command_encoder(&Default::default());
    let probe = check.record(&device, &mut encoder, grid, &views).unwrap();
    queue.submit([encoder.finish()]);
    probe.start();
    probe.wait(&device).unwrap()
}

#[test]
fn a_distance_is_as_steep_as_one_and_a_scaled_field_as_its_scale() {
    let ball = |p: Vec3| p.length() - 1.0;
    let steep = |p: Vec3| 3.0 * ball(p);
    // Infinity and NaN, as a script may leave, say nothing of how steep the rest is.
    let broken = |p: Vec3| match p.x {
        x if x > 0.5 => f32::INFINITY,
        x if x < -0.5 => f32::NAN,
        _ => ball(p),
    };
    let found = steepness(&grid(), &[&ball, &steep, &broken]);
    // Along an axis through the ball's centre, neighbouring voxels differ by a voxel's
    // width; elsewhere by less.
    assert!((found[0] - 1.0).abs() < 1e-3, "{found:?}");
    assert!((found[1] - 3.0).abs() < 3e-3, "{found:?}");
    assert!(found[2] <= 1.0 + 1e-3 && found[2] > 0.9, "{found:?}");
}

/// A field that slopes across the axes changes along each by only its share of the slope:
/// a plane four times as steep as a distance, facing along the diagonal, changes by 4/√3
/// a voxel along each axis. The gradient's length sees the whole slope.
#[test]
fn a_field_sloping_across_the_axes_is_as_steep_as_its_whole_slope() {
    let diagonal = Vec3::ONE.normalize();
    let plane = |p: Vec3| p.dot(diagonal);
    let steep_plane = |p: Vec3| 4.0 * plane(p);
    let found = steepness(&grid(), &[&plane, &steep_plane]);
    // The measure takes off what rounding to half floats can have added, up to 1/2048 of
    // each value, so it can come out a little under the slope.
    assert!((found[0] - 1.0).abs() < 2e-3, "{found:?}");
    assert!((found[1] - 4.0).abs() < 8e-3, "{found:?}");
}

/// Only the field about its surface is measured: away from it a field may be steeper, as
/// a voxelized mesh's coarse grid interpolated can be, without slowing the march; and a
/// field with no surface measures nothing.
#[test]
fn only_the_field_about_the_surface_is_measured() {
    let ball = |p: Vec3| p.length() - 1.0;
    // A distance at the surface, five times as steep from 0.3 away out.
    let steep_away = |p: Vec3| {
        let d = ball(p);
        if d > 0.3 { 0.3 + 5.0 * (d - 0.3) } else { d }
    };
    let no_surface = |p: Vec3| ball(p) + 10.0;
    let found = steepness(&grid(), &[&steep_away, &no_surface]);
    assert!((found[0] - 1.0).abs() < 1e-3, "{found:?}");
    assert_eq!(found[1], 0.0, "{found:?}");
}
