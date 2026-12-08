//! Engine-independent geometry for distill.
//!
//! Nothing here depends on Bevy or on a GPU API, so it can be unit tested on any
//! machine. Types that are uploaded to the GPU are plain `#[repr(C)]` structs whose
//! layout matches the WGSL structs they are read as.

pub mod bvh;
pub mod geometry;
pub mod grid;

pub use bvh::{Bvh, BvhError, GpuBvhNode, GpuTriangle};
pub use geometry::{Aabb, Triangle};
pub use grid::{GridError, SdfGrid};
