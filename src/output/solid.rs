//! Finds out whether a model can become a solid with true faces, which CAD programs and machine shops
//! need, and what is in the way if it cannot.

use bevy::math::DVec3;
use distill_bevy::{ExactMesher, NotExact};
use distill_core::{SparseField, TriangleMesh};
use distill_solid::{Problem, build, check, recognise};

/// What there is to say about the solid of a model. All of it is in model units.
pub struct Examined {
    /// The mesh that the faces were looked for on.
    pub mesh: TriangleMesh,
    /// The length of the side of a voxel.
    pub voxel: f32,
    /// How many faces the solid has, or how many were found if it could not be built.
    pub faces: usize,
    /// Straight lines where one face ends and the next begins. They follow the calculated edges of the
    /// solid, or the triangles if it could not be built.
    pub outline: Vec<[DVec3; 2]>,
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
    let of_found = (found.list().len(), found.outline());
    let ((faces, outline), problems) = match build(found) {
        Ok(solid) => {
            let of_solid = (solid.face_count(), solid.outline());
            let checked = check(solid, &grid.bounds(), &mut surface).await?;
            (of_solid, checked.err().unwrap_or_default())
        }
        Err(problems) => (of_found, problems),
    };
    Ok(Examined {
        mesh,
        voxel: grid.voxel_size,
        faces,
        outline,
        problems,
    })
}
