//! Writing the result as PNG slices, one per layer of the grid.

use std::path::PathBuf;

use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_bevy::SdfData;
use distill_core::Field;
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
    for ((entity, read), name) in read.into_iter().zip(names) {
        let field = Field::sparse(&read);
        let layers = field.grid.resolution.y;
        let path = |i: u32| dir.join(format!("{name}_{}_{i:03}.png", file_tag(kind)));
        count += match kind {
            SliceKind::Occupancy => write_slices(layers, path, occupancy(&field)),
            SliceKind::SignedDistance => write_slices(layers, path, signed_distance(&field)),
            SliceKind::AbsoluteDistance => write_slices(layers, path, absolute_distance(&field)),
            SliceKind::MaximumSurfaceProjection => {
                write_slices(1, path, |_| max_surface_projection(&field))
            }
        }?;
        info!("Slices for entity {entity:?} written to {}.", dir.display());
    }
    Ok(Outcome::Slices { dir, count })
}

/// The least and greatest of `values`.
fn range(values: impl Iterator<Item = f32>) -> (f32, f32) {
    values.fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), value| {
        (low.min(value), high.max(value))
    })
}

/// Writes `slice`'s image of each of `layers` layers to its `path`, returning how many.
/// Each is let go of once written: all of a large grid's together take gigabytes.
fn write_slices(
    layers: u32,
    path: impl Fn(u32) -> PathBuf + Sync,
    slice: impl Fn(u32) -> DynamicImage + Sync,
) -> Result<usize, CommandError> {
    let written = in_parallel(layers, |i| {
        let path = path(i);
        slice(i)
            .save(&path)
            .map_err(|error| CommandError::new(format!("Cannot write {}: {error}", path.display())))
    });
    written
        .into_iter()
        .try_fold(0, |count, slice| slice.map(|()| count + 1))
}

/// What `layer` gives for each of `layers` layers: on every thread the CPU offers, as each
/// reads its layer's voxels alone.
fn in_parallel<T: Send>(layers: u32, layer: impl Fn(u32) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
    let per_thread = layers.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..layers)
            .step_by(per_thread as usize)
            .map(|start| {
                let layer = &layer;
                scope.spawn(move || {
                    (start..(start + per_thread).min(layers))
                        .map(layer)
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("a slice's thread does not panic"))
            .collect()
    })
}

fn signed_distance(field: &Field) -> impl Fn(u32) -> DynamicImage + Sync {
    let n = field.grid.resolution;
    let (min_val, max_val) = range(field.values_held());
    let abs_max = min_val.abs().max(max_val.abs());
    info!(min = min_val, max = max_val, abs_max = abs_max);

    move |y| {
        let mut img = RgbImage::new(n.z, n.x);
        for z in 0..n.z {
            for x in 0..n.x {
                let value = field.at(UVec3::new(x, y, z));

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
        img.into()
    }
}

fn absolute_distance(field: &Field) -> impl Fn(u32) -> DynamicImage + Sync {
    let n = field.grid.resolution;
    let (min_val, max_val) = range(field.values_held().map(f32::abs));
    info!(min = min_val, max = max_val);

    move |y| {
        let mut img = GrayImage::new(n.z, n.x);
        for z in 0..n.z {
            for x in 0..n.x {
                let value = field.at(UVec3::new(x, y, z)).abs();

                // Normalize to 0..255
                let normalized = ((value - min_val) / (max_val - min_val)).clamp(0.0, 1.0);
                let pixel_value = (normalized * 255.0) as u8;

                let img_x = z;
                let img_y = n.x - x - 1;
                img.put_pixel(img_x, img_y, Luma([pixel_value]));
            }
        }
        img.into()
    }
}

fn occupancy(field: &Field) -> impl Fn(u32) -> DynamicImage + Sync {
    let n = field.grid.resolution;
    move |y| {
        let mut img = GrayImage::new(n.z, n.x);
        for z in 0..n.z {
            for x in 0..n.x {
                let value = field.at(UVec3::new(x, y, z));
                // White outside, black inside.
                let pixel_value = if value < 0.0 { 0 } else { 255 };

                let img_x = z;
                let img_y = n.x - x - 1;
                img.put_pixel(img_x, img_y, Luma([pixel_value]));
            }
        }
        img.into()
    }
}

fn max_surface_projection(field: &Field) -> DynamicImage {
    let n = field.grid.resolution;
    // Each row of the image, across x, on a thread of its own.
    let rows = in_parallel(n.z, |z| {
        let mut row = GrayImage::new(1, n.x);
        for x in 0..n.x {
            let mut max_density = 0.0f32;

            for y in 0..n.y {
                let d = field.at(UVec3::new(x, y, z)).abs();

                // surface-enhanced density
                let density = 1.0 / (d + 1e-3);

                max_density = max_density.max(density);
            }

            let pixel_value = ((max_density / (max_density + 10.0)) * 255.0) as u8;
            row.put_pixel(0, n.x - 1 - x, Luma([pixel_value]));
        }
        row
    });
    let mut img = GrayImage::new(n.z, n.x);
    for (z, row) in rows.iter().enumerate() {
        for (_, y, pixel) in row.enumerate_pixels() {
            img.put_pixel(z as u32, y, *pixel);
        }
    }

    img.into()
}
