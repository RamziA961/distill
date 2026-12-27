//! The sizes of the buffers that [`crate::TrueDistances`] and [`crate::RemoveCrumbs`] need while
//! they run. A field is created only if these fit on the GPU too.
//!
//! This applies to every field, even in a pipeline without such a step. Otherwise, the grid that
//! a mesh is voxelized on would depend on the steps, and adding one could cause the mesh to be
//! voxelized again.

use glam::UVec3;

/// The size in bytes of a `SurfacePoint` in `true_distances.wesl`. There is one for each corner
/// of the cells.
pub(crate) const POINT_BYTES: u64 = 8;

/// The size in bytes of the points found in each brick. There is one for each corner of the
/// brick's cell, packed into a word.
pub(crate) const FOUND_BYTES: u64 = 8 * 4;

/// The size in bytes of the points that the corners of a grid of `cells` know.
pub(crate) fn points_bytes(cells: UVec3) -> u64 {
    (cells + 1).as_u64vec3().element_product() * POINT_BYTES
}

/// The size in bytes of the points found in `bricks`.
pub(crate) fn found_bytes(bricks: u32) -> u64 {
    u64::from(bricks) * FOUND_BYTES
}

/// For each brick, the number of parts there is room for, and the number of bytes that say which
/// part each voxel is in. These are `PARTS` and `LABEL_WORDS` in `remove_crumbs.wesl`.
const PARTS: u64 = 16;
const LABEL_BYTES: u64 = 81 * 4;

/// The number of texels that say which voxels of a brick are loose, which is `LOOSE_WORDS` in
/// `remove_crumbs.wesl`, and the number for the point of a loose piece that a corner knows.
const LOOSE_VOXEL_TEXELS: u64 = 16;
const LOOSE_CORNER_TEXELS: u64 = 2;

/// The size in bytes of the labels that say which part each voxel of `bricks` is in.
pub(crate) fn label_bytes(bricks: u32) -> u64 {
    u64::from(bricks) * LABEL_BYTES
}

/// The length of `parents` and `sizes` in `remove_crumbs.wesl`, in words. They have an entry for
/// every part of `bricks`, one for each of `cells`, and the one at index 0.
///
/// This always fits in a buffer. With the most bricks allowed, their parts take a fifth of a
/// buffer. The cells take at most half of one, because [`points_bytes`] needs twice as much and
/// has to fit too.
pub(crate) fn parts(cells: UVec3, bricks: u32) -> u64 {
    1 + u64::from(bricks) * PARTS + cells.as_u64vec3().element_product()
}

/// The number of texels that say which voxels of `bricks` are loose.
pub(crate) fn loose_voxel_texels(bricks: u32) -> u64 {
    u64::from(bricks) * LOOSE_VOXEL_TEXELS
}

/// The number of texels for the points of loose pieces that the corners of `cells` know.
pub(crate) fn loose_corner_texels(cells: UVec3) -> u64 {
    (cells + 1).as_u64vec3().element_product() * LOOSE_CORNER_TEXELS
}

/// Whether the buffers and textures whose size depends on the grid fit on the GPU. `most_bytes`
/// is the size of the largest buffer that it allows.
pub(crate) fn fits(cells: UVec3, limits: &wgpu::Limits, most_bytes: u64) -> bool {
    points_bytes(cells) <= most_bytes && loose_corner_texels(cells) <= most_texels(limits)
}

/// The most bricks for which the other buffers and textures fit. `most_bytes` is the size of the
/// largest buffer that the GPU allows.
pub(crate) fn most_bricks(limits: &wgpu::Limits, most_bytes: u64) -> u32 {
    let most = (most_bytes / LABEL_BYTES).min(most_texels(limits) / LOOSE_VOXEL_TEXELS);
    u32::try_from(most).unwrap_or(u32::MAX)
}

/// The most texels that a 2D texture can have.
fn most_texels(limits: &wgpu::Limits) -> u64 {
    u64::from(limits.max_texture_dimension_2d).pow(2)
}
