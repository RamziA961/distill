use std::{fs::File, io::BufWriter, path::Path};

use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_bevy::SdfData;
use distill_core::{TriangleMesh, surface_nets};

use crate::{output::new_output_dir, utils::input_utils::is_modifier};

/// On E, meshes every computed SDF and writes it as OBJ and STL into a new folder in
/// `temp/`, in the source mesh's local space.
pub fn export_meshes(
    input: Res<ButtonInput<KeyCode>>,
    sdfs: Query<(Entity, &SdfData)>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    if !input.just_pressed(KeyCode::KeyE) || input.get_pressed().any(|key| is_modifier(*key)) {
        return;
    }

    let dir = match new_output_dir("export") {
        Ok(dir) => dir,
        Err(error) => {
            error!("Cannot create the export folder: {error}");
            return;
        }
    };

    for (entity, sdf) in sdfs.iter() {
        let values = match sdf.read_back(&device, &queue) {
            None => {
                warn!("Entity {entity:?} is not voxelized yet. Skipping export.");
                continue;
            }
            Some(Err(error)) => {
                error!("Cannot read the SDF of entity {entity:?}: {error}");
                continue;
            }
            Some(Ok(values)) => values,
        };

        let mesh = surface_nets(&sdf.grid, &values);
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
