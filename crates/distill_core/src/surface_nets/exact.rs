//! Makes a mesh whose vertices lie exactly on the surface, with sharp edges and corners. This is
//! known as dual contouring.
//!
//! The usual mesh only knows the distance at the voxels, so it rounds off every edge by about half
//! a voxel. Here the distance can be asked for at any point: see [`Distances`]. The mesh is made in
//! five steps:
//!
//! 1. `unclear` finds out where the solid goes on from cell to cell, if the grid cannot tell.
//! 2. `crossings` finds where the surface crosses the edges of the cells, and which way it faces
//!    there. Each crossing gives a plane that touches the surface.
//! 3. `vertex` places the vertex of each sheet at the point nearest to all of its planes. On a flat
//!    face that is the face itself, and at an edge or a corner it is where the faces meet.
//! 4. [`Probe::onto_surface`] moves each vertex the last bit onto the surface.
//! 5. `flips` turns the edges of the triangles until they follow the sharp edges.
//!
//! The grid still says which cells the surface passes through, so a detail that is too small for
//! the grid is missing here too.

mod crossings;
mod flips;
mod unclear;
mod vertex;

#[cfg(test)]
mod tests;

use super::{SurfaceNet, crossed_cells};
use crate::{Distances, Field, TriangleMesh, distances::Probe, parallel};
use crossings::Crossings;

/// Makes a mesh of `surface`, with vertices exactly on it and with sharp edges. `field` holds the
/// same surface on a grid, and says which cells it passes through.
///
/// The mesh is as whole as that of [`surface_nets`](super::surface_nets()). Where the grid cannot tell
/// whether the solid goes on, that one leaves a gap, and this one asks `surface`.
///
/// # Errors
///
/// If `surface` cannot give a distance.
pub async fn exact_mesh<S: Distances>(
    field: &Field<'_>,
    surface: &mut S,
) -> Result<TriangleMesh, S::Error> {
    let mut probe = Probe::new(surface, field.grid.voxel_size);
    let crossed = crossed_cells(field).await;
    let joined = unclear::sides_with_solid(&field.grid, &crossed, &mut probe).await?;
    let mut net = SurfaceNet::new(field, &crossed, joined).await;
    let crossings = Crossings::find(&field.grid, &net.sheets, &mut probe).await?;
    let placed = parallel::each(net.sheets.len() as u32, |sheet| {
        let sheet = sheet as usize;
        let low = field.grid.voxel_center(net.sheets[sheet].cell);
        let planes = crossings.of_sheet(sheet, low, field.grid.voxel_size);
        // Where the grid's surface and the exact one lie on different sides of a voxel, the exact
        // one may not cross the cell's edges. The vertex of the usual mesh is then a good place to
        // start.
        match vertex::nearest_to(&planes) {
            Some(vertex) => low + field.grid.voxel_size * vertex,
            None => net.positions[sheet],
        }
    });
    net.positions = probe.onto_surface(placed).await?;
    let mut mesh = net.into_mesh().await;
    flips::follow_edges(&mut mesh, &mut probe).await?;
    Ok(mesh)
}
