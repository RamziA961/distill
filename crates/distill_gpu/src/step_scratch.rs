//! The sizes of the buffers that [`crate::TrueDistances`] and [`crate::RemoveCrumbs`] need while
//! they run. A field is made only if these fit on the GPU too.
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

/// For each brick, how many parts there is room for, and the bytes that say which part each voxel
/// is in. These are `PARTS` and `LABEL_WORDS` in `remove_crumbs.wesl`.
const PARTS: u64 = 16;
const LABEL_BYTES: u64 = 81 * 4;

/// The texels that say which voxels of a brick are loose, `LOOSE_WORDS` in `remove_crumbs.wesl`,
/// and those for the point of a loose piece that a corner knows.
const LOOSE_VOXEL_TEXELS: u64 = 16;
const LOOSE_CORNER_TEXELS: u64 = 2;

/// Bytes that say which part each voxel of `bricks` is in.
pub(crate) fn label_bytes(bricks: u32) -> u64 {
    u64::from(bricks) * LABEL_BYTES
}

/// The length of `parents` and `sizes` in `remove_crumbs.wesl`, in words: the parts of `bricks`, one
/// for each of `cells`, and the one at index 0. This always fits in a buffer. With the most bricks
/// allowed, their parts take a fifth of one. The cells take at most half, because
/// [`points_bytes`] needs twice as much and has to fit too.
pub(crate) fn parts(cells: UVec3, bricks: u32) -> u64 {
    1 + u64::from(bricks) * PARTS + cells.as_u64vec3().element_product()
}

/// Texels that say which voxels of `bricks` are loose.
pub(crate) fn loose_voxel_texels(bricks: u32) -> u64 {
    u64::from(bricks) * LOOSE_VOXEL_TEXELS
}

/// Texels for the points of loose pieces that the corners of `cells` know.
pub(crate) fn loose_corner_texels(cells: UVec3) -> u64 {
    (cells + 1).as_u64vec3().element_product() * LOOSE_CORNER_TEXELS
}

/// Whether the buffers and textures whose size depends on the grid fit the GPU. `most_bytes` is the
/// largest buffer it allows.
pub(crate) fn fits(cells: UVec3, limits: &wgpu::Limits, most_bytes: u64) -> bool {
    points_bytes(cells) <= most_bytes && loose_corner_texels(cells) <= most_texels(limits)
}

/// The most bricks for which the other buffers and textures fit. `most_bytes` is the largest buffer
/// the GPU allows.
pub(crate) fn most_bricks(limits: &wgpu::Limits, most_bytes: u64) -> u32 {
    let most = (most_bytes / LABEL_BYTES).min(most_texels(limits) / LOOSE_VOXEL_TEXELS);
    u32::try_from(most).unwrap_or(u32::MAX)
}

/// The most texels a 2D texture can have.
fn most_texels(limits: &wgpu::Limits) -> u64 {
    u64::from(limits.max_texture_dimension_2d).pow(2)
}
