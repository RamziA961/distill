//! The buffers [`crate::TrueDistances`] and [`crate::RemoveCrumbs`] take while they run, past
//! the fields every step has: how large they are, so a field is made only where they fit too.
//!
//! Every field allows for them, not only those of a pipeline with such a step: the grid a
//! mesh is voxelized on would otherwise change with the steps, and adding one could voxelize
//! the mesh again.

use glam::UVec3;

/// Bytes of a `SurfacePoint` in `true_distances.wesl`, one for each cell's corner.
pub(crate) const POINT_BYTES: u64 = 8;

/// Bytes of the points found in each brick: one packed in a word for each of its cell's
/// corners.
pub(crate) const FOUND_BYTES: u64 = 8 * 4;

/// Bytes of the points the corners of a grid of `cells` know of.
pub(crate) fn points_bytes(cells: UVec3) -> u64 {
    (cells + 1).as_u64vec3().element_product() * POINT_BYTES
}

/// Bytes of the points found in `bricks`.
pub(crate) fn found_bytes(bricks: u32) -> u64 {
    u64::from(bricks) * FOUND_BYTES
}

/// The parts of a solid there is room for, for each brick, and the bytes telling which of them
/// each of its voxels is in: `PARTS` and `LABEL_WORDS` in `remove_crumbs.wesl`.
const PARTS: u64 = 16;
const LABEL_BYTES: u64 = 81 * 4;

/// Texels telling which voxels of a brick are loose, `LOOSE_WORDS` in `remove_crumbs.wesl`,
/// and what a corner knows of what is.
const LOOSE_VOXEL_TEXELS: u64 = 16;
const LOOSE_CORNER_TEXELS: u64 = 2;

/// Bytes telling the part each voxel of `bricks` is in.
pub(crate) fn label_bytes(bricks: u32) -> u64 {
    u64::from(bricks) * LABEL_BYTES
}

/// The parts of `bricks`, and one for each of `cells`, and one that is none: a word each in a
/// buffer. With as many bricks as [`most_bricks`] gives, those take a fifth of the largest
/// buffer, and the cells no more than half as [`points_bytes`] fits it.
pub(crate) fn parts(cells: UVec3, bricks: u32) -> u64 {
    1 + u64::from(bricks) * PARTS + cells.as_u64vec3().element_product()
}

/// Texels telling which voxels of `bricks` are loose.
pub(crate) fn loose_voxel_texels(bricks: u32) -> u64 {
    u64::from(bricks) * LOOSE_VOXEL_TEXELS
}

/// Texels of what the corners of a grid of `cells` know of what is loose.
pub(crate) fn loose_corner_texels(cells: UVec3) -> u64 {
    (cells + 1).as_u64vec3().element_product() * LOOSE_CORNER_TEXELS
}

/// Whether the steps' buffers and textures for a grid of `cells` fit `limits`, with buffers of
/// `most_bytes`, however few bricks a field on it has.
pub(crate) fn fits(cells: UVec3, limits: &wgpu::Limits, most_bytes: u64) -> bool {
    points_bytes(cells) <= most_bytes && loose_corner_texels(cells) <= most_texels(limits)
}

/// The most bricks a step can go over within `limits`, with buffers of `most_bytes`.
pub(crate) fn most_bricks(limits: &wgpu::Limits, most_bytes: u64) -> u32 {
    let most = (most_bytes / LABEL_BYTES).min(most_texels(limits) / LOOSE_VOXEL_TEXELS);
    u32::try_from(most).unwrap_or(u32::MAX)
}

/// The most texels of a texture filled row after row.
fn most_texels(limits: &wgpu::Limits) -> u64 {
    u64::from(limits.max_texture_dimension_2d).pow(2)
}
