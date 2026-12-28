//! Getting work to the GPU without holding up the app or the desktop.
//!
//! What the work is, such as voxelizing a mesh or running steps, is up to the modules that ask for
//! it.

pub(crate) mod jobs;
pub(crate) mod on_demand;
pub(crate) mod slabs;
pub(crate) mod support;
