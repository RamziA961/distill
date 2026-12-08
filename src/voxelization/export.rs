use std::{fs::File, io::BufWriter, path::Path};

use bevy::prelude::*;
use distill_core::{TriangleMesh, surface_nets};

use crate::{
    utils::input_utils::is_modifier,
    voxelization::{VoxelizationData, VoxelizationState, output_dir},
};

/// On E, meshes every computed SDF and writes it to `temp/` as OBJ and STL, in the source
/// mesh's local space.
pub fn export_meshes(
    input: Res<ButtonInput<KeyCode>>,
    voxel_query: Query<(Entity, &VoxelizationData)>,
    images: Res<Assets<Image>>,
) {
    if !input.just_pressed(KeyCode::KeyE) || input.get_pressed().any(|key| is_modifier(*key)) {
        return;
    }

    let dir = match output_dir() {
        Ok(dir) => dir,
        Err(error) => {
            error!("Cannot create the export folder: {error}");
            return;
        }
    };

    for (entity, voxel_data) in voxel_query.iter() {
        if voxel_data.state != VoxelizationState::Computed {
            warn!("Entity {entity:?} is not voxelized yet. Skipping export.");
            continue;
        }
        let Some(values) = voxel_data
            .data
            .as_ref()
            .and_then(|data| images.get(&data.signed_distance_field))
            .and_then(|image| image.data.as_deref())
        else {
            error!("The SDF of entity {entity:?} is not available on the CPU.");
            continue;
        };

        let mesh = surface_nets(&voxel_data.grid, bytemuck::cast_slice(values));
        if mesh.is_empty() {
            warn!("The SDF of entity {entity:?} has no surface. Nothing exported.");
            continue;
        }

        for (extension, write) in [
            ("obj", TriangleMesh::write_obj as fn(&TriangleMesh, _) -> _),
            ("stl", TriangleMesh::write_stl),
        ] {
            let path = dir.join(format!("{entity}.{extension}"));
            match write_file(&path, &mesh, write) {
                Ok(()) => info!(
                    vertices = mesh.positions.len(),
                    triangles = mesh.triangles.len(),
                    "Exported entity {entity:?} to {}",
                    path.display()
                ),
                Err(error) => error!("Cannot write {}: {error}", path.display()),
            }
        }
    }
}

fn write_file(
    path: &Path,
    mesh: &TriangleMesh,
    write: fn(&TriangleMesh, BufWriter<File>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    write(mesh, BufWriter::new(File::create(path)?))
}
