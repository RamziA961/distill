//! A BVH over each mesh's triangles, which voxelizing walks to find the closest triangle
//! and the winding number.

use bevy::prelude::*;
use distill_core::{Bvh, BvhError};

mod mesh_triangles;

use mesh_triangles::{MeshTrianglesError, mesh_triangles};

/// Triangles per BVH leaf.
const LEAF_SIZE: usize = 4;

/// Builds a BVH for every mesh marked with [`BvhTargetMarker`].
pub struct BvhPlugin;

impl Plugin for BvhPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, bvh_system);
    }
}

/// The BVH built for an entity's mesh.
#[derive(Component, Debug)]
pub struct BvhData(pub Bvh);

/// Why a mesh got no BVH.
#[derive(Debug, thiserror::Error)]
enum BuildError {
    #[error(transparent)]
    Triangles(#[from] MeshTrianglesError),
    #[error(transparent)]
    Bvh(#[from] BvhError),
}

fn build_bvh(mesh: &Mesh) -> Result<Bvh, BuildError> {
    Ok(Bvh::build(&mesh_triangles(mesh)?, LEAF_SIZE)?)
}

/// Marks an entity whose mesh needs a BVH.
#[derive(Debug, Clone, Component)]
pub struct BvhTargetMarker;

type AwaitingBvh = (With<BvhTargetMarker>, Without<BvhData>);

/// Builds a BVH for each mesh that awaits one, once it has loaded.
fn bvh_system(
    mut commands: Commands,
    mesh_handles: Query<(Entity, &Mesh3d), AwaitingBvh>,
    meshes: Res<Assets<Mesh>>,
) {
    for (entity, mesh_handle) in mesh_handles.iter() {
        // The mesh may still be loading.
        let Some(mesh) = meshes.get(mesh_handle) else {
            continue;
        };

        match build_bvh(mesh) {
            Ok(bvh) => {
                info!(
                    triangles = bvh.triangles().len(),
                    nodes = bvh.nodes().len(),
                    "BVH built for entity {entity:?}"
                );
                commands.entity(entity).insert(BvhData(bvh));
            }
            Err(error) => {
                error!("Cannot build a BVH for entity {entity:?}: {error}");
                commands.entity(entity).remove::<BvhTargetMarker>();
            }
        }
    }
}
