//! distill's model, independent of any engine: meshes, fields, and the objects they are saved
//! in.
//!
//! Nothing here depends on Bevy or on a GPU API, so it can be unit tested on any machine. Types
//! that are uploaded to the GPU are plain `#[repr(C)]` structs, laid out like the shader structs
//! that read them.

mod bvh;
mod field;
mod geometry;
mod grid;
mod mesh;
mod model_unit;
pub mod object;
pub mod parallel;
mod shape;
mod sparse;
mod surface_nets;
mod work_box;

pub use bvh::{Bvh, BvhError, GpuBoundary, GpuBvhNode, GpuDipole, GpuTriangle};
pub use field::{Field, Hit, Hits};
pub use geometry::{Aabb, Triangle};
pub use grid::{GridError, MAX_AXIS_VOXELS, SdfGrid};
pub use mesh::{ReadMeshError, TriangleMesh};
pub use model_unit::{LengthUnit, ModelUnit, ModelUnitError};
pub use shape::{Level, Piece, Section, Shape};
pub use sparse::{BAND_VOXELS, BRICK, SparseField};
pub use surface_nets::surface_nets;
pub use work_box::{WorkBox, WorkBoxError};
