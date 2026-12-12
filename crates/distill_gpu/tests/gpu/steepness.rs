//! Finding how steep a field is.

use distill_core::{Aabb, SdfGrid};
use distill_gpu::{SteepnessCheck, sdf_texture_descriptor};
use glam::Vec3;

use super::{gpu, voxels};

/// A grid around a ball of radius 1 at the origin. 37 is not a multiple of the workgroup
/// size.
fn grid() -> SdfGrid {
    SdfGrid::fit(&Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)), 37, 4).unwrap()
}

/// How steep each of `fields` is, sampled on `grid`.
fn steepness(grid: &SdfGrid, fields: &[&dyn Fn(Vec3) -> f32]) -> Option<Vec<f32>> {
    let (device, queue) = gpu()?;
    let n = grid.resolution;
    let textures: Vec<wgpu::Texture> = fields
        .iter()
        .map(|field| {
            let mut descriptor = sdf_texture_descriptor(grid);
            descriptor.usage |= wgpu::TextureUsages::COPY_DST;
            let texture = device.create_texture(&descriptor);
            let values: Vec<f32> = voxels(grid).map(|v| field(grid.voxel_center(v))).collect();
            queue.write_texture(
                texture.as_image_copy(),
                bytemuck::cast_slice(&values),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(n.x * 4),
                    rows_per_image: Some(n.y),
                },
                texture.size(),
            );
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
    Some(probe.wait(&device).unwrap())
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
    let Some(found) = steepness(&grid(), &[&ball, &steep, &broken]) else {
        return;
    };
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
    let Some(found) = steepness(&grid(), &[&plane, &steep_plane]) else {
        return;
    };
    assert!((found[0] - 1.0).abs() < 1e-3, "{found:?}");
    assert!((found[1] - 4.0).abs() < 4e-3, "{found:?}");
}
