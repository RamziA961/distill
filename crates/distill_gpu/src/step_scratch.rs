//! The buffers [`crate::TrueDistances`] takes while it runs, past the fields every step has:
//! how large they are, so a field is made only where they fit too.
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

/// The most bricks points can be found in, with buffers of `most_bytes`.
pub(crate) fn most_bricks(most_bytes: u64) -> u32 {
    u32::try_from(most_bytes / FOUND_BYTES).unwrap_or(u32::MAX)
}
