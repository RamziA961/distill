//! Writing the result as a mesh: OBJ and STL.

use bevy::prelude::*;
use distill_core::{Field, surface_nets};
use distill_protocol::MeshFormat;
use strum::IntoEnumIterator;

use super::{ReadBack, cannot_write};
use crate::{
    command::{CommandError, Outcome},
    files::Folder,
};

/// Meshes each of `fields` and writes it into `folder` under its name as `format`, or as each
/// there is, in the source mesh's local space.
pub(super) fn write_meshes(
    folder: Folder,
    format: Option<MeshFormat>,
    fields: impl Iterator<Item = (ReadBack, String)>,
) -> Result<Outcome, CommandError> {
    let mut files = Vec::new();
    let mut problems = Vec::new();
    for ((entity, read), name) in fields {
        let mesh = surface_nets(&Field::sparse(&read));
        if mesh.is_empty() {
            problems.push(format!("The result has no surface to write as {name}."));
            continue;
        }
        for format in MeshFormat::iter().filter(|each| format.is_none_or(|only| only == *each)) {
            let file = format!("{name}.{}", format.extension());
            let path = folder.path().join(&file);
            let written = folder.write(&file, |out| match format {
                MeshFormat::Stl => mesh.write_stl(out),
                MeshFormat::Obj => mesh.write_obj(out),
            });
            match written {
                Ok(()) => {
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
    let dir = folder.path().to_path_buf();
    folder
        .finish()
        .map_err(|error| cannot_write(&dir, &error))?;
    Ok(Outcome::Written { dir, files })
}
