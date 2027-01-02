//! Turns a model into a solid that CAD programs can open.
//!
//! A mesh only has triangles. CAD programs and machine shops need true faces: one plane for a flat
//! side, and one cylinder for a hole. This never looks at how the model was made. It only asks for the
//! distance to the surface, so it does not matter who wrote a script. There are four stages:
//!
//! 1. [`recognise`] finds the faces.
//! 2. [`build`] calculates the edges and corners where they meet, which gives a [`Solid`].
//! 3. [`check`] compares that with the model.
//! 4. [`write_step`] writes it as a STEP file.
//!
//! Any of them can find that a model has no such solid, and then says [what is wrong](Problem), where,
//! and [what usually helps](Kind::help).
//!
//! ```
//! use distill_core::{Aabb, Distances, Field, SdfGrid, exact_mesh};
//! use distill_solid::{Surface, build, check, recognise, write_step};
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
//! let Ok(faces) = recognise(mesh, grid.voxel_size, &mut Ball).await;
//! assert!(faces.unrecognised().is_empty());
//! let [face] = faces.list() else { panic!("one face") };
//! assert!(matches!(face.surface, Surface::Sphere(ball) if (ball.radius - 0.8).abs() < 1e-5));
//!
//! // The solid can be written once it was compared with the ball.
//! let solid = build(faces).unwrap();
//! let Ok(checked) = check(solid, &grid.bounds(), &mut Ball).await;
//! let file = write_step(&checked.unwrap(), "ball");
//! assert!(file.contains("SPHERICAL_SURFACE"));
//! # });
//! ```
//!
//! # Words used here
//!
//! - **Surface**: a plane, cylinder, cone, sphere or torus, which goes on past the model.
//! - **Face**: the part of the model that lies on one surface.
//! - **Sample**: a point on the model and the way it faces there. There is one for each triangle.
//! - **Edge** and **corner**: where two faces meet, and where edges do.
//! - **Border**: a closed way along the edges of a face. A face with a hole has two.
//! - **Seam**: an edge where one face goes on smoothly into the next.
//! - **Patch**: a few samples next to each other, from which a surface is guessed.

mod build;
mod check;
mod face_map;
mod fit;
#[cfg(test)]
mod formulas;
mod net;
mod path;
mod problem;
mod recognise;
mod samples;
mod solid;
mod spline;
mod step;
mod surface;

pub use build::build;
pub use check::{Checked, check};
pub use face_map::{FaceMap, MappedFace, Shape};
pub use problem::{Kind, Problem};
pub use recognise::{Cause, Face, Faces, Place, recognise};
pub use solid::Solid;
pub use step::write_step;
pub use surface::{Axis, Cone, Cylinder, Plane, Sphere, Surface, Torus};
