//! The parts of distill that need neither a GPU nor a window: meshes, fields, and the files that
//! objects are saved in.
//!
//! `distill_script`, `distill_gpu`, `distill_bevy` and the app build on this. `distill_gpu` computes
//! fields on the GPU from the types here, and the app uses it to open, save, measure and export.
//! Nothing here depends on Bevy or on a GPU, so it can be tested on any machine.
//!
//! # From a mesh to a field and back
//!
//! distill does not work on a mesh itself, but on a *field*: the distance to the nearest surface,
//! at every point of a grid. This makes a field from a cube, measures it, and makes a mesh of it
//! again. The app does the first part on the GPU, which is far faster, but the types are the same:
//!
//! ```
//! use distill_core::{Bvh, Field, SdfGrid, TriangleMesh, surface_nets};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # futures_lite::future::block_on(async {
//! // Read a cube with sides of 2, from its corners and its faces.
//! let cube = TriangleMesh::read_obj(
//!     "
//!     v -1 -1 -1
//!     v  1 -1 -1
//!     v  1  1 -1
//!     v -1  1 -1
//!     v -1 -1  1
//!     v  1 -1  1
//!     v  1  1  1
//!     v -1  1  1
//!     f 1 4 3 2
//!     f 5 6 7 8
//!     f 1 2 6 5
//!     f 3 4 8 7
//!     f 2 3 7 6
//!     f 1 5 8 4
//!     ",
//! )?;
//!
//! // Sort its triangles, so that the nearest one to a point is found quickly.
//! let triangles: Vec<_> = cube.iter_triangles().collect();
//! let bvh = Bvh::build(&triangles, 4)?;
//!
//! // Measure the distance to it at every point of a grid. It is negative inside.
//! let grid = SdfGrid::fit(&bvh.bounds(), 32, 4)?;
//! let distances: Vec<f32> = grid
//!     .indices()
//!     .map(|index| {
//!         let point = grid.voxel_center(index);
//!         let distance = bvh.closest_distance(point);
//!         let inside = bvh.winding_number(point) > 0.5;
//!         if inside { -distance } else { distance }
//!     })
//!     .collect();
//!
//! // Measure its volume, and make a mesh of it.
//! let field = Field::new(grid, &distances).expect("one distance per voxel");
//! assert!((field.volume() - 8.0).abs() < 0.1);
//! let mesh = surface_nets(&field).await;
//! assert!(!mesh.is_empty());
//! # Ok(())
//! # })
//! # }
//! ```
//!
//! # Words used here
//!
//! - **Field**: the distance to the nearest surface at every point of a grid, also called an SDF
//!   (signed distance field). It is negative inside the solid.
//! - **Voxel**: one small cube of the grid. The field's value is that at its centre.
//! - **Brick**: the values of 8 × 8 × 8 voxels near the surface. A [`SparseField`] only has bricks
//!   there, which saves a lot of memory.
//! - **Model unit**: the unit that a mesh's own coordinates are in. Everything is computed in it.
//!   How long it is in reality is a [`ModelUnit`], which only matters for scripts with lengths in
//!   millimetres, for what the user sees, and for exports.
//!
//! # Where to find things
//!
//! - **Meshes**: [`TriangleMesh`] reads and writes the files. [`Bvh`] finds the nearest triangle.
//!   [`MeshCheck`] finds what is wrong with one, such as holes. [`Raycaster`] finds the triangle that
//!   a ray meets first.
//! - **Fields**: [`SdfGrid`] says where the voxels are. [`Field`] answers questions about a field,
//!   such as its volume or where a ray hits it. [`surface_nets()`] turns it into a mesh, or
//!   [`exact_mesh`] if the distance is known between the voxels too: see [`Distances`]. [`Shape`]
//!   describes it in numbers.
//! - **Objects**: [`object`] reads and writes `.distill` files. A [`WorkBox`] takes the place of
//!   the mesh in an object that has none.
//! - **Threads**: [`parallel`] shares work between them. In a browser, which has none, it lets long work
//!   pause instead, so that the page can draw.

mod bvh;
mod distances;
mod field;
mod geometry;
mod grid;
mod groups;
mod mesh;
mod model_unit;
pub mod object;
pub mod parallel;
#[cfg(test)]
mod random;
mod shape;
mod sparse;
mod surface_nets;
mod tree;
mod work_box;

pub use bvh::{Bvh, BvhError, GpuBoundary, GpuDipole, GpuTriangle};
pub use distances::{Change, Distances, Probe};
pub use field::{Field, Hit, Hits};
pub use geometry::{Aabb, Triangle, volume_inside};
pub use grid::{GridError, MAX_AXIS_VOXELS, SdfGrid};
pub use mesh::{MeshCheck, Raycaster, ReadMeshError, TriangleMesh};
pub use model_unit::{LengthUnit, ModelUnit, ModelUnitError};
pub use shape::{Level, Piece, Section, Shape};
pub use sparse::{BAND_VOXELS, BRICK, SparseField};
pub use surface_nets::{exact_mesh, surface_nets};
pub use tree::GpuBvhNode;
pub use work_box::{WorkBox, WorkBoxError};
