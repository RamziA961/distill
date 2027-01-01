//! Finds the flat and round faces of a model.
//!
//! A mesh only has triangles. CAD programs and machine shops need true faces: one plane for a flat
//! side, and one cylinder for a hole. [`recognise`] finds them. It never looks at how the model was
//! made. It only asks for the distance to the surface, so it does not matter who wrote a script.
//!
//! ```
//! use distill_core::{Aabb, Distances, Field, SdfGrid, exact_mesh};
//! use distill_solid::{Surface, recognise};
//! use glam::Vec3;
//!
//! /// A ball with a radius of 0.8.
//! struct Ball;
//!
//! impl Distances for Ball {
//!     type Error = std::convert::Infallible;
//!     async fn at(&mut self, points: &[Vec3]) -> Result<Vec<f32>, Self::Error> {
//!         Ok(points.iter().map(|point| point.length() - 0.8).collect())
//!     }
//! }
//!
//! # futures_lite::future::block_on(async {
//! // The mesh says roughly where the surface is.
//! let grid = SdfGrid::fit(&Aabb::new(Vec3::NEG_ONE, Vec3::ONE), 32, 4).unwrap();
//! let centers: Vec<Vec3> = grid.indices().map(|voxel| grid.voxel_center(voxel)).collect();
//! let Ok(distances) = Ball.at(&centers).await;
//! let field = Field::new(grid, &distances).unwrap();
//! let Ok(mesh) = exact_mesh(&field, &mut Ball).await;
//!
//! // Its thousands of triangles are a single face.
//! let Ok(faces) = recognise(&mesh, grid.voxel_size, &mut Ball).await;
//! assert!(faces.unrecognised().is_empty());
//! let [face] = faces.list() else { panic!("one face") };
//! assert!(matches!(face.surface, Surface::Sphere(ball) if (ball.radius - 0.8).abs() < 1e-5));
//! # });
//! ```
//!
//! # Words used here
//!
//! - **Surface**: a plane, cylinder, cone, sphere or torus, which goes on past the model.
//! - **Face**: the part of the model that lies on one surface.
//! - **Sample**: a point on the model and the way it faces there. There is one for each triangle.
//! - **Patch**: a few samples next to each other, from which a surface is guessed.

mod fit;
mod recognise;
mod samples;
mod surface;

pub use recognise::{Face, Faces, Place, recognise};
pub use surface::{Axis, Cone, Cylinder, Plane, Sphere, Surface, Torus};
