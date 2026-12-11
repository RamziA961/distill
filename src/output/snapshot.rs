use std::path::PathBuf;

use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_bevy::SdfData;
use distill_protocol::SliceKind;
use image::{DynamicImage, GrayImage, Luma, Rgb, RgbImage};

use super::{PickedSliceKind, export_names, output_dir, read_back};
use crate::{
    command::{CommandError, Outcome},
    object::OpenObject,
};

/// The short name slice files carry for `kind`.
fn file_tag(kind: SliceKind) -> &'static str {
    match kind {
        SliceKind::Occupancy => "occ",
        SliceKind::SignedDistance => "sd",
        SliceKind::AbsoluteDistance => "ad",
        SliceKind::MaximumSurfaceProjection => "msp",
    }
}

struct SliceStack(Vec<DynamicImage>);

/// Writes every computed SDF as PNG slices of `kind`, or the picked kind, into
/// `dir` or a new folder in `temp/`, named starting with `name` or after the object.
pub fn export_slices(
    In((dir, kind, name)): In<(Option<PathBuf>, Option<SliceKind>, Option<String>)>,
    picked: Res<PickedSliceKind>,
    object: Option<Res<OpenObject>>,
    sdfs: Query<(Entity, &SdfData)>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) -> Result<Outcome, CommandError> {
    let kind = kind.unwrap_or(picked.0);
    let read = read_back(&sdfs, &device, &queue)?;
    let names = export_names(name, object.as_deref(), read.len())?;
    let dir = output_dir(dir, "snapshot")?;
    let mut count = 0;
    for ((entity, sdf, voxels), name) in read.into_iter().zip(names) {
        let n = sdf.grid.resolution;
        let SliceStack(slices) = match kind {
            SliceKind::Occupancy => occupancy_visualization(&voxels, n),
            SliceKind::SignedDistance => signed_distance_visualization(&voxels, n),
            SliceKind::AbsoluteDistance => absolute_distance_visualization(&voxels, n),
            SliceKind::MaximumSurfaceProjection => max_surface_projection(&voxels, n),
        };
        for (i, slice) in slices.iter().enumerate() {
            let path = dir.join(format!("{name}_{}_{i:03}.png", file_tag(kind)));
            slice.save(&path).map_err(|error| {
                CommandError::new(format!("Cannot write {}: {error}", path.display()))
            })?;
            count += 1;
        }
        info!("Slices for entity {entity:?} written to {}.", dir.display());
    }
    Ok(Outcome::Slices { dir, count })
}

/// Where voxel `(x, y, z)` of a grid of `n` voxels is stored, as `SdfGrid::linear_index`.
fn voxel_index(n: UVec3, x: u32, y: u32, z: u32) -> usize {
    x as usize + (y as usize + z as usize * n.y as usize) * n.x as usize
}

fn signed_distance_visualization(voxels: &[f32], n: UVec3) -> SliceStack {
    // Find min/max for normalization
    let min_val = voxels.iter().cloned().fold(f32::INFINITY, f32::min);
    let max_val = voxels.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
    let abs_max = min_val.abs().max(max_val.abs());
    info!(min = min_val, max = max_val, abs_max = abs_max);

    let mut slices = Vec::with_capacity(n.y as usize);

    for y in 0..n.y {
        let mut img = RgbImage::new(n.z, n.x);

        for z in 0..n.z {
            for x in 0..n.x {
                let index = voxel_index(n, x, y, z);
                let value = voxels[index];

                // Normalize value to [-1.0, 1.0]
                let normalized = (value / abs_max).clamp(-1.0, 1.0);

                // Negative is inside: blue. Positive is outside: red. Near the surface: green.
                let (r, g, b) = if normalized < -0.01 {
                    (0, 0, 255) // inside
                } else if normalized > 0.01 {
                    (255, 0, 0) // outside
                } else {
                    (0, 255, 0) // near surface
                };

                let img_x = z;
                let img_y = n.x - x - 1;
                img.put_pixel(img_x, img_y, Rgb([r, g, b]));
            }
        }
        slices.insert(y as usize, img.into());
    }

    SliceStack(slices)
}

fn absolute_distance_visualization(voxels: &[f32], n: UVec3) -> SliceStack {
    let unsigned_voxels = voxels.iter().map(|f| f.abs()).collect::<Vec<_>>();

    // Find min/max for normalization
    let min_val = unsigned_voxels
        .iter()
        .cloned()
        .fold(f32::INFINITY, f32::min);
    let max_val = unsigned_voxels
        .iter()
        .cloned()
        .fold(f32::NEG_INFINITY, f32::max);
    info!(min = min_val, max = max_val);

    let mut slices = Vec::with_capacity(n.y as usize);

    for y in 0..n.y {
        let mut img = GrayImage::new(n.z, n.x);

        for z in 0..n.z {
            for x in 0..n.x {
                let index = voxel_index(n, x, y, z);
                let value = unsigned_voxels[index];

                // Normalize to 0..255
                let normalized = ((value - min_val) / (max_val - min_val)).clamp(0.0, 1.0);
                let pixel_value = (normalized * 255.0) as u8;

                let img_x = z;
                let img_y = n.x - x - 1;
                img.put_pixel(img_x, img_y, Luma([pixel_value]));
            }
        }
        slices.insert(y as usize, img.into());
    }

    SliceStack(slices)
}

fn occupancy_visualization(voxels: &[f32], n: UVec3) -> SliceStack {
    // Find min/max for normalization
    let min_val = voxels.iter().cloned().fold(f32::INFINITY, f32::min);
    let max_val = voxels.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
    info!(min = min_val, max = max_val);

    let mut slices = Vec::with_capacity(n.y as usize);

    for y in 0..n.y {
        let mut img = GrayImage::new(n.z, n.x);

        for z in 0..n.z {
            for x in 0..n.x {
                let index = voxel_index(n, x, y, z);
                let value = voxels[index];

                // Normalize to 0..255
                let normalized = if value < 0.0 { 0.0 } else { 1.0 };
                let pixel_value = (normalized * 255.0) as u8;

                let img_x = z;
                let img_y = n.x - x - 1;
                img.put_pixel(img_x, img_y, Luma([pixel_value]));
            }
        }
        slices.insert(y as usize, img.into());
    }

    SliceStack(slices)
}

fn max_surface_projection(voxels: &[f32], n: UVec3) -> SliceStack {
    let mut img = GrayImage::new(n.z, n.x);

    for z in 0..n.z {
        for x in 0..n.x {
            let mut max_density = 0.0f32;

            for y in 0..n.y {
                let index = voxel_index(n, x, y, z);
                let d = voxels[index].abs();

                // surface-enhanced density
                let density = 1.0 / (d + 1e-3);

                max_density = max_density.max(density);
            }

            let pixel_value = ((max_density / (max_density + 10.0)) * 255.0) as u8;

            let img_x = z;
            let img_y = n.x - 1 - x;

            img.put_pixel(img_x, img_y, Luma([pixel_value]));
        }
    }

    SliceStack(vec![img.into()])
}
