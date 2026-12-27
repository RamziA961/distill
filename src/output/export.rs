//! Writes the result as a mesh, in the OBJ or STL format.

use std::path::Path;

use bevy::prelude::*;
use distill_core::{Field, surface_nets};
use distill_protocol::MeshFormat;

use super::{ReadBack, cannot_write};
use crate::{
    command::{CommandError, Outcome},
    files::Writer,
};

/// Turns each of `fields` into a mesh that is `scale` times as large, and writes it into `folder`
/// under its name, in the given `format`.
pub(super) fn write_meshes(
    folder: &Path,
    writer: &mut Writer,
    format: MeshFormat,
    scale: f32,
    fields: impl Iterator<Item = (ReadBack, String)>,
) -> Result<Outcome, CommandError> {
    let fields: Vec<(ReadBack, String)> = fields.collect();
    let path = |name: &str| folder.join(format!("{name}.{}", format.extension()));
    writer.claim(fields.iter().map(|(_, name)| path(name)))?;
    let mut files = Vec::new();
    let mut problems = Vec::new();
    for ((entity, read), name) in fields {
        let mesh = surface_nets(&Field::sparse(&read)).scaled(scale);
        if mesh.is_empty() {
            problems.push(format!("The result has no surface to write as {name}."));
            continue;
        }
        let path = path(&name);
        let written = writer.write(&path, |out| match format {
            MeshFormat::Stl => mesh.write_stl(out),
            MeshFormat::Obj => mesh.write_obj(out),
        });
        match written {
            Ok(_) => {
                info!(
                    vertices = mesh.positions.len(),
                    triangles = mesh.triangles.len(),
                    "Exported entity {entity:?} to {}",
                    path.display()
                );
                files.push(path);
            }
            Err(error) => problems.push(cannot_write(&path, &error).to_string()),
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
    let dir = folder.to_path_buf();
    Ok(Outcome::Written { dir, files })
}
