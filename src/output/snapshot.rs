//! Writes the result as PNG slices, one for each layer of the grid.

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

use bevy::prelude::*;
use distill_core::{Field, SparseField, parallel};
use distill_protocol::SliceKind;
use image::{DynamicImage, GrayImage, Luma, Rgb, RgbImage, codecs::png::PngEncoder};

use super::{Exported, ReadBack, cannot_write};
use crate::{
    error::UserError,
    files::{self, Pack, Writer},
};

/// The short name for `kind` that is part of the names of slice files.
fn file_tag(kind: SliceKind) -> &'static str {
    match kind {
        SliceKind::Occupancy => "occ",
        SliceKind::SignedDistance => "sd",
        SliceKind::AbsoluteDistance => "ad",
        SliceKind::MaximumSurfaceProjection => "msp",
    }
}

/// The extension of the single file to which slices of `kind` are written.
pub fn extension(kind: SliceKind) -> &'static str {
    match kind {
        SliceKind::MaximumSurfaceProjection => "png",
        _ => "zip",
    }
}

/// The name of the single file to which slices of `kind` are written, for the model `name`.
pub fn file_name(name: &str, kind: SliceKind) -> String {
    format!("{name}_{}.{}", file_tag(kind), extension(kind))
}

/// Where slices are written.
pub(super) enum SlicesIn {
    /// Each slice is a file in a folder.
    Folder(PathBuf),
    /// All slices are in one file.
    File(PathBuf, Pack),
}

impl SlicesIn {
    fn path(&self) -> &Path {
        match self {
            Self::Folder(path) | Self::File(path, _) => path,
        }
    }

    fn write(
        &self,
        writer: &Writer,
        name: &str,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<()> {
        match self {
            Self::Folder(folder) => writer.write(&folder.join(name), write).map(|_| ()),
            Self::File(_, pack) => pack.write(name, write),
        }
    }

    /// Finishes writing the `count` slices, and returns what was written.
    fn finish(self, writer: &Writer, count: usize) -> Result<Exported, UserError> {
        match self {
            Self::Folder(folder) => Ok(Exported::Slices { dir: folder, count }),
            Self::File(path, pack) => {
                (pack.finish())
                    .and_then(|contents| writer.write(&path, |out| out.write_all(&contents)))
                    .map_err(|error| cannot_write(&path, &error))?;
                Ok(Exported::Files {
                    dir: path.parent().unwrap_or(Path::new("")).to_path_buf(),
                    files: vec![path],
                    about_size: None,
                    meshes: Vec::new(),
                })
            }
        }
    }
}

/// Writes each of `fields` to `into` as PNG slices of `kind`, whose names start with the name of
/// the field.
pub(super) async fn write_slices(
    into: SlicesIn,
    writer: &mut Writer,
    kind: SliceKind,
    fields: impl Iterator<Item = (ReadBack, String)>,
) -> Result<Exported, UserError> {
    let fields: Vec<(ReadBack, String)> = fields.collect();
    let layers = |field: &SparseField| match kind {
        SliceKind::MaximumSurfaceProjection => 1,
        _ => field.grid().resolution.y,
    };
    let file = |name: &str, i: u32| format!("{name}_{}_{i:03}.png", file_tag(kind));
    match &into {
        SlicesIn::File(path, _) => writer.claim([path.clone()]),
        SlicesIn::Folder(folder) => writer.claim(fields.iter().flat_map(|(read, name)| {
            (0..layers(&read.field)).map(move |i| folder.join(file(name, i)))
        })),
    }?;
    let writer = &*writer;
    let mut count = 0;
    for (read, name) in fields {
        let field = Field::sparse(&read.field);
        let layers = layers(&read.field);
        let file = |i: u32| file(&name, i);
        count += match kind {
            SliceKind::Occupancy => {
                write_layers(&into, writer, layers, file, occupancy(&field)).await
            }
            SliceKind::SignedDistance => {
                write_layers(&into, writer, layers, file, signed_distance(&field)).await
            }
            SliceKind::AbsoluteDistance => {
                write_layers(&into, writer, layers, file, absolute_distance(&field)).await
            }
            SliceKind::MaximumSurfaceProjection => {
                write_layers(&into, writer, layers, file, |_| {
                    max_surface_projection(&field)
                })
                .await
            }
        }?;
        info!(
            "Slices for entity {:?} written to {}.",
            read.entity,
            into.path().display()
        );
    }
    into.finish(writer, count)
}

/// The smallest and the largest of `values`.
fn range(values: impl Iterator<Item = f32>) -> (f32, f32) {
    values.fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), value| {
        (low.min(value), high.max(value))
    })
}

/// Writes the image that `slice` returns for each of `layers` layers to `into`, under the name
/// from `file`. Returns how many were written. Each image is dropped once it has been written,
/// because all images of a large grid together would take gigabytes.
async fn write_layers(
    into: &SlicesIn,
    writer: &Writer,
    layers: u32,
    file: impl Fn(u32) -> String + Sync,
    slice: impl Fn(u32) -> DynamicImage + Sync,
) -> Result<usize, UserError> {
    let written = files::each_while_drawing(layers, |i| {
        let file = file(i);
        let written = into.write(writer, &file, |out| {
            let image = slice(i);
            (image.write_with_encoder(PngEncoder::new(out))).map_err(std::io::Error::other)
        });
        written.map_err(|error| cannot_write(&into.path().join(&file), &error))
    })
    .await;
    written
        .into_iter()
        .try_fold(0, |count, slice| slice.map(|()| count + 1))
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

                // Normalize the value to -1 to 1.
                let normalized = (value / abs_max).clamp(-1.0, 1.0);

                // Inside, where the value is negative, is blue. Outside is red, and close to the
                // surface is green.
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

                // Normalize the value to 0 to 1, which becomes 0 to 255.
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
                let solid = field.is_solid(UVec3::new(x, y, z));
                // Outside is white, and inside is black.
                let pixel_value = if solid { 0 } else { 255 };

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
    // Compute several rows of the image, which go along x, at the same time.
    let rows = parallel::each(n.z, |z| {
        let mut row = GrayImage::new(1, n.x);
        for x in 0..n.x {
            let mut max_density = 0.0f32;

            for y in 0..n.y {
                let d = field.at(UVec3::new(x, y, z)).abs();

                // This density is highest at the surface.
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
