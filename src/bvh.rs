use bevy::prelude::*;
use distill_core::Bvh;

mod mesh_triangles;

use mesh_triangles::mesh_triangles;

/// Triangles per BVH leaf.
const LEAF_SIZE: usize = 4;

pub struct BvhPlugin;

impl Plugin for BvhPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, bvh_system);
    }
}

/// The BVH built for an entity's mesh.
#[derive(Component, Debug)]
pub struct BvhData(pub Bvh);

/// Marks an entity whose mesh needs a BVH.
#[derive(Debug, Clone, Component)]
pub struct BvhTargetMarker;

#[allow(clippy::type_complexity)]
fn bvh_system(
    mut commands: Commands,
    mesh_handles: Query<(Entity, &Mesh3d), (With<BvhTargetMarker>, Without<BvhData>)>,
    meshes: Res<Assets<Mesh>>,
) {
    for (entity, mesh_handle) in mesh_handles.iter() {
        // The mesh may still be loading.
        let Some(mesh) = meshes.get(mesh_handle) else {
            continue;
        };

        let bvh = mesh_triangles(mesh)
            .map_err(|e| e.to_string())
            .and_then(|triangles| Bvh::build(&triangles, LEAF_SIZE).map_err(|e| e.to_string()));

        match bvh {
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
