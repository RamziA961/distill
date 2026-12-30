//! Makes a mesh whose vertices lie exactly on the surface, with sharp edges and corners. This is
//! known as dual contouring.
//!
//! The usual mesh only knows the distance at the voxels, so it rounds off every edge by about half
//! a voxel. Here the distance can be asked for at any point: see [`Distances`]. The mesh is made in
//! four steps, each in a module of its own:
//!
//! 1. `crossings` finds where the surface crosses the edges of the cells, and which way it faces
//!    there. Each crossing gives a plane that touches the surface.
//! 2. `vertex` places the vertex of each sheet at the point nearest to all of its planes. On a flat
//!    face that is the face itself, and at an edge or a corner it is where the faces meet.
//! 3. `settle` moves each vertex the last bit onto the surface.
//! 4. `flips` turns the edges of the triangles until they follow the sharp edges.
//!
//! The grid still says which cells the surface passes through, so a detail that is too small for
//! the grid is missing here too.

mod crossings;
mod flips;
mod settle;
mod vertex;

#[cfg(test)]
mod tests;

use glam::Vec3;

use super::SurfaceNet;
use crate::{Field, TriangleMesh, parallel};
use crossings::Crossings;

/// How far to each side of a point the slope is measured, in voxels. Much less, and the distances
/// are too alike for a float to tell apart. Much more, and it takes in the other side of a sharp
/// edge.
const SLOPE_REACH: f32 = 0.02;

/// Something that knows the distance to a surface at any point, and not only at the voxels of a
/// grid.
#[expect(
    async_fn_in_trait,
    reason = "whether the future can be sent to another thread is up to each implementation"
)]
pub trait Distances {
    /// Why it could not say.
    type Error;

    /// The distance at each of `points`, negative in the solid. Many points are asked for at once,
    /// so that a GPU can work on all of them together.
    async fn at(&mut self, points: &[Vec3]) -> Result<Vec<f32>, Self::Error>;
}

/// Makes a mesh of `surface`, with vertices exactly on it and with sharp edges. `field` holds the
/// same surface on a grid, and says which cells it passes through.
///
/// The mesh is as whole as that of [`surface_nets`](super::surface_nets()): both have the same
/// parts.
///
/// # Errors
///
/// If `surface` cannot give a distance.
pub async fn exact_mesh<S: Distances>(
    field: &Field<'_>,
    surface: &mut S,
) -> Result<TriangleMesh, S::Error> {
    let mut net = SurfaceNet::new(field);
    let mut probe = Probe {
        surface,
        voxel: field.grid.voxel_size,
    };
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
    net.positions = settle::onto_surface(placed, &mut probe).await?;
    let mut mesh = net.into_mesh();
    flips::follow_edges(&mut mesh, &mut probe).await?;
    Ok(mesh)
}

/// Asks about a surface.
struct Probe<'a, S> {
    surface: &'a mut S,
    /// The width of a voxel, in model units.
    voxel: f32,
}

impl<S: Distances> Probe<'_, S> {
    /// The distance at each of `points`.
    async fn distances(&mut self, points: &[Vec3]) -> Result<Vec<f32>, S::Error> {
        self.surface.at(points).await
    }

    /// How the distance changes at each of `points` along each axis. It points out of the solid,
    /// and its length is 1 if the distances are true ones.
    async fn slopes(&mut self, points: &[Vec3]) -> Result<Vec<Vec3>, S::Error> {
        let reach = SLOPE_REACH * self.voxel;
        let sides: Vec<Vec3> = (points.iter())
            .flat_map(|point| {
                Vec3::AXES.into_iter().flat_map(move |axis| {
                    let side = reach * axis;
                    [point + side, point - side]
                })
            })
            .collect();
        let distances = self.distances(&sides).await?;
        Ok((distances.as_chunks().0.iter())
            .map(|[right, left, up, down, front, back]| {
                Vec3::new(right - left, up - down, front - back) / (2.0 * reach)
            })
            .collect())
    }
}
