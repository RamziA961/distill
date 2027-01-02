//! Builds a solid from the faces of a model: its edges, its corners, and which of them belong to
//! each face.
//!
//! The mesh only says what is next to what. Each corner and each edge is calculated from the
//! surfaces that meet there, so they are as exact as the faces, and do not depend on the size of
//! the triangles.
//!
//! 1. [`outline`] follows the borders between faces over the mesh. Each piece of border, from one
//!    junction to the next, is a chain.
//! 2. [`contact`] finds out how the two faces beside each chain meet there.
//! 3. [`corners`] turns the junctions into corners, and [`edges`] turns the chains into edges. Both
//!    ask [`meet`] for the points where several surfaces meet. [`curve`] finds the curve of an edge.
//! 4. [`bodies`] sorts the faces into separate bodies, and finds which have a void inside.

mod bodies;
mod contact;
mod corners;
mod curve;
mod edges;
mod meet;
mod outline;

#[cfg(test)]
mod tests;

use glam::DVec3;

use crate::{
    problem::Problem,
    recognise::Faces,
    solid::{Border, Solid, SolidFace, Stretch},
    surface::Surface,
};
use contact::Contact;
use edges::Edges;
use outline::Outline;

/// How far a curve can be from its edge besides how far off the faces are, in voxels.
const EXACT: f64 = 1e-3;

/// The same for an edge or a corner and its faces. Two bores that should have the same size can
/// differ a little, because someone rounded a number. Their edges then pass each other closer than
/// anyone could make them, and count as meeting.
const ALLOWED: f64 = 5e-3;

/// The furthest that an edge or a corner can be from where the mesh has it, in voxels.
const MOST_MOVED: f64 = 3.0;

/// Builds the solid that `faces` enclose.
///
/// # Errors
///
/// If the faces do not fit together. What is found first can hide more: a place that was not
/// recognised leaves nothing to build there, for example.
pub fn build(faces: Faces) -> Result<Solid, Vec<Problem>> {
    if !faces.unrecognised().is_empty() {
        let places = faces.unrecognised().iter().cloned();
        return Err(places.map(Problem::NotRecognised).collect());
    }
    let net = &faces.net;
    if net.len() == 0 {
        return Err(vec![Problem::Empty]);
    }
    if let Some(open) = net.opening() {
        return Err(vec![Problem::Open(net.middle(open))]);
    }
    let mut builder = Builder::new(&faces, &[]);
    let crossings = builder.crossings();
    if !crossings.is_empty() {
        builder = Builder::new(&faces, &crossings);
    }
    let mut corners = builder.corners()?;
    let edges = builder.edges(&mut corners)?;
    let sides = builder.solid_faces(&edges);
    let of_triangles = builder.outline.of;
    Ok(Solid {
        bodies: bodies::bodies(net, &of_triangles)?,
        corners: corners.points,
        edges: edges.list,
        gap: edges.gap,
        faces: sides,
        of_triangles,
        net: faces.net,
    })
}

struct Builder<'a> {
    faces: &'a Faces,
    outline: Outline,
    /// How the faces meet along each chain of the outline.
    contacts: Vec<Contact>,
}

/// The surfaces around a place, and how far off they can be.
struct Around {
    surfaces: Vec<Surface>,
    /// How far a curve that follows them can be from where they meet.
    exact: f64,
    /// How far an edge or a corner can be from any of them.
    allowed: f64,
}

impl<'a> Builder<'a> {
    /// Looks at how the faces meet. `crossings` are the points where edges cross, if those are
    /// known.
    fn new(faces: &'a Faces, crossings: &[DVec3]) -> Self {
        let mut builder = Self {
            faces,
            outline: Outline::follow(faces, crossings),
            contacts: Vec::new(),
        };
        builder.contacts = (builder.outline.chains.iter())
            .map(|chain| {
                let places = chain.vertices.iter().map(|vertex| faces.net.place(*vertex));
                Contact::new(
                    chain,
                    places.collect(),
                    builder.around(&chain.between),
                    faces.net.voxel,
                )
            })
            .collect();
        builder
    }

    fn voxel(&self) -> f64 {
        self.faces.net.voxel
    }

    /// The surfaces of the given parts and the planes that cut them, each once.
    fn around(&self, parts: &[usize]) -> Around {
        let mut surfaces: Vec<Surface> = Vec::new();
        let mut off: f64 = 0.0;
        for part in parts {
            let part = &self.outline.parts[*part];
            let face = &self.faces.list()[part.face];
            off = off.max(face.off);
            let cut = part.cut.map(Surface::Plane);
            for surface in [face.surface].into_iter().chain(cut) {
                if !surfaces.contains(&surface) {
                    surfaces.push(surface);
                }
            }
        }
        // What was fitted to points that are a little off can be that much off as well.
        let [exact, allowed] = [EXACT, ALLOWED].map(|most| most * self.voxel() + 2.0 * off);
        Around {
            surfaces,
            exact,
            allowed,
        }
    }

    /// The faces of the solid, which is one for each part of the mesh.
    fn solid_faces(&self, edges: &Edges) -> Vec<SolidFace> {
        let border = |border: &Border| -> Border {
            (border.iter())
                .filter_map(|stretch| {
                    let edge = edges.of_chains[stretch.edge]?;
                    Some(Stretch { edge, ..*stretch })
                })
                .collect()
        };
        (self.outline.parts.iter())
            .map(|part| {
                let face = &self.faces.list()[part.face];
                SolidFace {
                    surface: face.surface,
                    faces_out: face.faces_out,
                    borders: part.borders.iter().map(border).collect(),
                }
            })
            .collect()
    }
}
