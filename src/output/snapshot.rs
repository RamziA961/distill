use crate::{keymap::Action, output::new_output_dir};
use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_bevy::SdfData;
use image::{DynamicImage, GrayImage, Luma, Rgb, RgbImage};

/// What the slices show, picked beside the button that writes them.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SnapshotType {
    #[default]
    Occupancy,
    SignedDistance,
    AbsoluteDistance,
    MaximumSurfaceProjection,
}

impl SnapshotType {
    pub const ALL: [Self; 4] = [
        Self::Occupancy,
        Self::SignedDistance,
        Self::AbsoluteDistance,
        Self::MaximumSurfaceProjection,
    ];

    /// The name the slice-type picker shows.
    pub fn name(self) -> &'static str {
        match self {
            Self::Occupancy => "Occupancy",
            Self::SignedDistance => "Signed distance",
            Self::AbsoluteDistance => "Absolute distance",
            Self::MaximumSurfaceProjection => "Max surface projection",
        }
    }

    /// The short name snapshot files carry.
    fn file_tag(self) -> &'static str {
        match self {
            Self::Occupancy => "occ",
            Self::SignedDistance => "sd",
            Self::AbsoluteDistance => "ad",
            Self::MaximumSurfaceProjection => "msp",
        }
    }
}

struct SliceStack(Vec<DynamicImage>);

/// On [`Action::ExportSlices`], writes every computed SDF as PNG slices of the picked
/// [`SnapshotType`] into a new folder in `temp/`.
pub fn snapshotter(
    mut actions: MessageReader<Action>,
    snapshot_type: Res<SnapshotType>,
    sdfs: Query<(Entity, &SdfData)>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    if !actions.read().any(|action| *action == Action::ExportSlices) {
        return;
    }

    let temp_path = match new_output_dir("snapshot") {
        Ok(dir) => dir,
        Err(error) => {
            error!("Cannot create the snapshot folder: {error}");
            return;
        }
    };

    info!("Processing snapshots for {} items.", sdfs.iter().count());

    for (entity, sdf) in sdfs.iter() {
        let voxels = match sdf.read_back(&device, &queue) {
            None => {
                warn!("Entity {entity:?} is not voxelized yet. Skipping snapshot.");
                continue;
            }
            Some(Err(error)) => {
                error!("Cannot read the SDF of entity {entity:?}: {error}");
                continue;
            }
            Some(Ok(values)) => values,
        };
        let voxels = voxels.as_slice();
        let n = sdf.grid.resolution;

        let SliceStack(slices) = match *snapshot_type {
            SnapshotType::Occupancy => occupancy_visualization(voxels, n),
            SnapshotType::SignedDistance => signed_distance_visualization(voxels, n),
            SnapshotType::AbsoluteDistance => absolute_distance_visualization(voxels, n),
            SnapshotType::MaximumSurfaceProjection => max_surface_projection(voxels, n),
        };

        for (i, slice) in slices.iter().enumerate() {
            let slice_path =
                temp_path.join(format!("{entity}_{}_{i:03}.png", snapshot_type.file_tag()));
            _ = slice.save(slice_path).map_err(|e| {
                error!(
                    "Failed to save snapshot for entity {:?} slice {}: {}",
                    entity, i, e
                )
            });
        }

        info!("Snapshot(s) for entity {:?} completed.", entity);
    }
}

fn signed_distance_visualization(voxels: &[f32], n: u32) -> SliceStack {
    // Find min/max for normalization
    let min_val = voxels.iter().cloned().fold(f32::INFINITY, f32::min);
    let max_val = voxels.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
    let abs_max = min_val.abs().max(max_val.abs());
    info!(min = min_val, max = max_val, abs_max = abs_max);

    let mut slices = Vec::with_capacity(n as usize);

    for y in 0..n {
        let mut img = RgbImage::new(n, n);

        for z in 0..n {
            for x in 0..n {
                let index = (x + y * n + z * n * n) as usize;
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
                let img_y = n - x - 1;
                img.put_pixel(img_x, img_y, Rgb([r, g, b]));
            }
        }
        slices.insert(y as usize, img.into());
    }

    SliceStack(slices)
}

fn absolute_distance_visualization(voxels: &[f32], n: u32) -> SliceStack {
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

    let mut slices = Vec::with_capacity(n as usize);

    for y in 0..n {
        let mut img = GrayImage::new(n, n);

        for z in 0..n {
            for x in 0..n {
                let index = (x + y * n + z * n * n) as usize;
                let value = unsigned_voxels[index];

                // Normalize to 0..255
                let normalized = ((value - min_val) / (max_val - min_val)).clamp(0.0, 1.0);
                let pixel_value = (normalized * 255.0) as u8;

                let img_x = z;
                let img_y = n - x - 1;
                img.put_pixel(img_x, img_y, Luma([pixel_value]));
            }
        }
        slices.insert(y as usize, img.into());
    }

    SliceStack(slices)
}

fn occupancy_visualization(voxels: &[f32], n: u32) -> SliceStack {
    // Find min/max for normalization
    let min_val = voxels.iter().cloned().fold(f32::INFINITY, f32::min);
    let max_val = voxels.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
    info!(min = min_val, max = max_val);

    let mut slices = Vec::with_capacity(n as usize);

    for y in 0..n {
        let mut img = GrayImage::new(n, n);

        for z in 0..n {
            for x in 0..n {
                let index = (x + y * n + z * n * n) as usize;
                let value = voxels[index];

                // Normalize to 0..255
                let normalized = if value < 0.0 { 0.0 } else { 1.0 };
                let pixel_value = (normalized * 255.0) as u8;

                let img_x = z;
                let img_y = n - x - 1;
                img.put_pixel(img_x, img_y, Luma([pixel_value]));
            }
        }
        slices.insert(y as usize, img.into());
    }

    SliceStack(slices)
}

fn max_surface_projection(voxels: &[f32], n: u32) -> SliceStack {
    let mut img = GrayImage::new(n, n);

    for z in 0..n {
        for x in 0..n {
            let mut max_density = 0.0f32;

            for y in 0..n {
                let index = (x + y * n + z * n * n) as usize;
                let d = voxels[index].abs();

                // surface-enhanced density
                let density = 1.0 / (d + 1e-3);

                max_density = max_density.max(density);
            }

            let pixel_value = ((max_density / (max_density + 10.0)) * 255.0) as u8;

            let img_x = z;
            let img_y = n - 1 - x;

            img.put_pixel(img_x, img_y, Luma([pixel_value]));
        }
    }

    SliceStack(vec![img.into()])
}
