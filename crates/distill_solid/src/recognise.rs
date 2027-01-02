//! Sorts the samples of a model into faces, each on one surface.
//!
//! 1. [`search`] goes through the whole model a few times, and looks for a face around one sample
//!    after the other.
//! 2. [`bend`] looks at how the surface bends around a sample, which rules out most kinds of
//!    surface at once.
//! 3. [`grow`] fits the kinds that are left to a small patch there. It lets the patch grow while the
//!    surface still fits, until it has the whole face.
//! 4. [`strips`] gives up what only looks like a face. A narrow strip of any smooth shape lies
//!    on some cylinder or torus, but the model goes on past it as if nothing ended there.
//! 5. [`tidy`] makes the faces agree with each other. It joins the parts of one face, and turns
//!    narrow faces around the axis of larger ones.
//! 6. [`edges`] makes the borders between the faces follow the edges of the model.
//! 7. [`places`] says what is left over, and why no face was found there.
//!
//! Until step 6, a sample only has a face if it was proved to lie on it. All of this changes a
//! [`draft::Draft`], and [`Faces`] is the finished answer.

mod bend;
mod draft;
mod edges;
mod grow;
mod places;
mod search;
mod strips;
mod tidy;

#[cfg(test)]
mod tests;

use distill_core::{Aabb, Distances, TriangleMesh};
use glam::DVec3;

use crate::{net::Net, samples::Samples, surface::Surface};
use draft::Draft;

/// Finds the faces of a model. `mesh` says roughly where its surface is and has triangles about as
/// large as `voxel`, as [`exact_mesh`](distill_core::exact_mesh) makes them. `surface` is the same
/// model, and the faces are found from its distances alone.
///
/// A model can have places that lie on none of the surfaces that are known here. They are part of
/// the answer: see [`Faces::unrecognised`].
///
/// This can take seconds. To stop it, drop the future.
///
/// # Errors
///
/// If `surface` cannot give a distance.
pub async fn recognise<S: Distances>(
    mesh: TriangleMesh,
    voxel: f32,
    surface: &mut S,
) -> Result<Faces, S::Error> {
    let samples = Samples::take(Net::new(mesh, voxel), surface).await?;
    let mut draft = Draft::new(&samples);
    draft.search().await;
    let (list, of_triangles, unrecognised) = draft.finish().await;
    Ok(Faces {
        net: samples.net,
        list,
        of_triangles,
        unrecognised,
    })
}

/// The faces of a model, and the mesh that they were found on.
pub struct Faces {
    pub(crate) net: Net,
    list: Vec<Face>,
    of_triangles: Vec<Option<u32>>,
    unrecognised: Vec<Place>,
}

/// A connected part of the model that lies on one surface. The ends of two posts can lie on the same
/// plane, and are two faces then.
#[derive(Clone, Copy, Debug)]
pub struct Face {
    pub surface: Surface,
    /// Whether the surface's [`normal`](Surface::normal) points out of the solid. For a hole it
    /// does not.
    pub faces_out: bool,
    /// The area, in square model units.
    pub area: f64,
    /// How far the model is from the surface, at the worst of the samples that were found to lie on
    /// it. This leaves out the triangles that lie across the face's edges.
    pub off: f64,
}

/// A part of the model that lies on no known surface.
#[derive(Clone, Debug)]
pub struct Place {
    /// A point on it.
    pub point: DVec3,
    /// The box around it.
    pub bounds: Aabb,
    /// The area, in square model units.
    pub area: f64,
    /// The triangles of the mesh that lie on it, by their positions in the mesh.
    pub triangles: Vec<u32>,
    pub cause: Cause,
}

/// Why a place has no face. Each needs another change to the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// It is narrower than a voxel, so there are not enough triangles to tell what it is.
    TooSmall,
    /// It goes on smoothly into the faces beside it, as where two shapes melt into each other.
    SoftSeam,
    /// It is neither flat nor round, and ends at edges. Gear teeth, threads and ovals are like that.
    FreeShape,
}

impl Faces {
    /// All faces.
    pub fn list(&self) -> &[Face] {
        &self.list
    }

    /// The face that each triangle of the mesh belongs to, as its index in [`list`](Self::list). A
    /// triangle that lies across an edge belongs to one of the faces there.
    pub fn of_triangles(&self) -> &[Option<u32>] {
        &self.of_triangles
    }

    /// Straight lines where one face ends and the next begins, or a place without a face does. They are
    /// sides of triangles, so this is only roughly where the edges are. [`Solid::outline`] follows the
    /// calculated ones.
    ///
    /// [`Solid::outline`]: crate::Solid::outline
    pub fn outline(&self) -> Vec<[DVec3; 2]> {
        let (net, of) = (&self.net, &self.of_triangles);
        (net.beside.iter().enumerate())
            .flat_map(|(triangle, beside)| {
                let sides = beside.iter().enumerate().filter(move |(_, other)| {
                    // Both triangles have this side. It counts for the first.
                    other.is_some_and(|other| {
                        triangle < other as usize && of[triangle] != of[other as usize]
                    })
                });
                sides.map(move |(side, _)| net.side(triangle, side).map(|at| net.place(at)))
            })
            .collect()
    }

    /// The places that no surface fits, from the largest.
    pub fn unrecognised(&self) -> &[Place] {
        &self.unrecognised
    }
}
