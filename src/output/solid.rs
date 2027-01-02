//! Finds out whether a model can become a solid with true faces, which CAD programs and machine shops
//! need, and what is in the way if it cannot.

use distill_bevy::{ExactMesher, NotExact};
use distill_core::{SparseField, TriangleMesh, parallel};
use distill_solid::{FaceMap, Problem, build, check, recognise};

/// What there is to say about the solid of a model. All of it is in model units.
pub struct Examined {
    /// The mesh that the faces were looked for on.
    pub mesh: TriangleMesh,
    /// The length of the side of a voxel.
    pub voxel: f32,
    /// The faces of the solid, or those that were found if it could not be built.
    pub faces: FaceMap,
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
    // Building the solid uses up what was found, so this has to be done before it is known whether
    // that works.
    let of_found = found.face_map();
    parallel::pause().await;
    let (faces, problems) = match build(found) {
        Ok(solid) => {
            let of_solid = solid.face_map();
            let checked = check(solid, &grid.bounds(), &mut surface).await?;
            (of_solid, checked.err().unwrap_or_default())
        }
        Err(problems) => (of_found, problems),
    };
    Ok(Examined {
        mesh,
        voxel: grid.voxel_size,
        faces,
        problems,
    })
}
