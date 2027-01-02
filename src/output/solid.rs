//! Finds out whether a model can become a solid with true faces, which CAD programs and machine shops
//! need, and what is in the way if it cannot.

use distill_bevy::{ExactMesher, NotExact};
use distill_core::{SparseField, TriangleMesh};
use distill_solid::{Problem, build, check, recognise};

/// What there is to say about the solid of a model. All of it is in model units.
pub struct Examined {
    /// The mesh that the faces were looked for on.
    pub mesh: TriangleMesh,
    /// The length of the side of a voxel.
    pub voxel: f32,
    /// How many faces were found.
    pub faces: usize,
    /// What is in the way of a solid. If this is empty, there is one, and it is the same as the
    /// model.
    pub problems: Vec<Problem>,
}

/// Tries to build the solid of a model. `field` is its result, and `exact` knows its exact surface.
pub(super) async fn examine(exact: &ExactMesher, field: SparseField) -> Result<Examined, NotExact> {
    let grid = field.grid();
    let mut surface = exact.surface().await?;
    let mesh = surface.mesh(&field).await?;
    // The field can be much larger than the mesh, and the rest takes the longest.
    drop(field);
    let found = recognise(mesh.clone(), grid.voxel_size, &mut surface).await?;
    let faces = found.list().len();
    let problems = match build(found) {
        Ok(solid) => {
            let checked = check(solid, &grid.bounds(), &mut surface).await?;
            checked.err().unwrap_or_default()
        }
        Err(problems) => problems,
    };
    Ok(Examined {
        mesh,
        voxel: grid.voxel_size,
        faces,
        problems,
    })
}
