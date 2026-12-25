//! Writing the result as a mesh: OBJ and STL.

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
use distill_core::{Field, TriangleMesh, surface_nets};
use distill_protocol::MeshFormat;
use strum::IntoEnumIterator;

use super::{export_names, output_dir, read_back};
use crate::{
    command::{CommandError, Outcome},
    object::OpenObject,
};

/// Meshes every computed SDF and writes it as `format`, or as each there is, into `dir` or a
/// new folder in `temp/`, in the source mesh's local space, named `name` or after the object.
pub fn export_mesh(
    In((dir, name, format)): In<(Option<PathBuf>, Option<String>, Option<MeshFormat>)>,
    object: Option<Res<OpenObject>>,
    sdfs: Query<(Entity, &SdfData)>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) -> Result<Outcome, CommandError> {
    let read = read_back(&sdfs, &device, &queue)?;
    let names = export_names(name, object.as_deref(), read.len())?;
    let dir = output_dir(dir, "export")?;
    let mut files = Vec::new();
    let mut problems = Vec::new();
    for ((entity, read), name) in read.into_iter().zip(names) {
        let mesh = surface_nets(&Field::sparse(&read));
        if mesh.is_empty() {
            problems.push(format!("The result has no surface to write as {name}."));
            continue;
        }
        for format in MeshFormat::iter().filter(|each| format.is_none_or(|only| only == *each)) {
            let path = dir.join(format!("{name}.{}", format.extension()));
            match write_file(&path, &mesh, format) {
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

fn write_file(path: &Path, mesh: &TriangleMesh, format: MeshFormat) -> std::io::Result<()> {
    let file = BufWriter::new(File::create(path)?);
    match format {
        MeshFormat::Stl => mesh.write_stl(file),
        MeshFormat::Obj => mesh.write_obj(file),
    }
}
