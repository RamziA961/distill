use std::{
    fs::File,
    io::BufWriter,
    path::{Path, PathBuf},
};

use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_bevy::SdfData;
use distill_core::{TriangleMesh, surface_nets};

use super::{output_dir, read_back};
use crate::command::{CommandError, Outcome};

/// Meshes every computed SDF and writes it as OBJ and STL into `dir`, or a new folder in
/// `temp/`, in the source mesh's local space.
pub fn export_mesh(
    In(dir): In<Option<PathBuf>>,
    sdfs: Query<(Entity, &SdfData)>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) -> Result<Outcome, CommandError> {
    let read = read_back(&sdfs, &device, &queue)?;
    let dir = output_dir(dir, "export")?;
    let mut files = Vec::new();
    let mut problems = Vec::new();
    for (entity, sdf, values) in read {
        let mesh = surface_nets(&sdf.grid, &values);
        if mesh.is_empty() {
            problems.push(format!("The SDF of {entity} has no surface."));
            continue;
        }
        for (extension, write) in [
            ("obj", TriangleMesh::write_obj as fn(&TriangleMesh, _) -> _),
            ("stl", TriangleMesh::write_stl),
        ] {
            let path = dir.join(format!("{entity}.{extension}"));
            match write_file(&path, &mesh, write) {
                Ok(()) => {
                    info!(
                        vertices = mesh.positions.len(),
                        triangles = mesh.triangles.len(),
                        "Exported entity {entity:?} to {}",
                        path.display()
                    );
                    files.push(path);
                }
                Err(error) => problems.push(format!("Cannot write {}: {error}", path.display())),
            }
        }
    }
    if files.is_empty() {
        return Err(CommandError::new(format!(
            "Nothing was exported. {}",
            problems.join(" ")
        )));
    }
    for problem in problems {
        warn!("{problem}");
    }
    Ok(Outcome::Written { dir, files })
}

fn write_file(
    path: &Path,
    mesh: &TriangleMesh,
    write: fn(&TriangleMesh, BufWriter<File>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    write(mesh, BufWriter::new(File::create(path)?))
}
