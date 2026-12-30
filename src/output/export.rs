//! Writes the result as a mesh, as STL, OBJ or glTF.

use std::path::Path;

use bevy::{prelude::*, tasks::futures_lite::future::or};
use distill_core::{Field, LengthUnit, TriangleMesh, surface_nets};
use distill_protocol::MeshFormat;

use super::{Exported, ReadBack, cannot_write, closing::Closing, units::MeshUnits};
use crate::{error::UserError, files::Writer};

/// Turns each of `fields` into a mesh with its numbers in `units`, and writes it into `folder`
/// under its name, in the given `format`. Making a mesh with sharp edges stops once distill is
/// `closing`.
pub(super) async fn write_meshes(
    folder: &Path,
    writer: &mut Writer,
    format: MeshFormat,
    units: MeshUnits,
    fields: impl Iterator<Item = (ReadBack, String)>,
    closing: &Closing,
) -> Result<Exported, UserError> {
    let fields: Vec<(ReadBack, String)> = fields.collect();
    let path = |name: &str| folder.join(format!("{name}.{}", format.extension()));
    writer.claim(fields.iter().map(|(_, name)| path(name)))?;
    let mut files = Vec::new();
    let mut problems = Vec::new();
    for (read, name) in fields {
        let mesh = or(mesh(&read), async { Err(closing.begun().await) }).await?;
        let mesh = mesh.scaled(units.scale());
        if mesh.is_empty() {
            problems.push(format!("The result has no surface to write as {name}."));
            continue;
        }
        let path = path(&name);
        let written = writer.write(&path, |out| match format {
            MeshFormat::Stl => mesh.write_stl(out),
            MeshFormat::Obj => {
                // Programs skip this comment, but it tells people the unit.
                let unit = units.unit().map_or("model units", LengthUnit::name);
                writeln!(out, "# Exported by distill, in {unit}")?;
                mesh.write_obj(out)
            }
            MeshFormat::Gltf => mesh.write_glb(out),
        });
        match written {
            Ok(_) => {
                info!(
                    vertices = mesh.positions.len(),
                    triangles = mesh.triangles.len(),
                    "Exported entity {:?} to {}",
                    read.entity,
                    path.display()
                );
                files.push(path);
            }
            Err(error) => problems.push(cannot_write(&path, &error).to_string()),
        }
    }
    if files.is_empty() {
        return Err(UserError::new(format!(
            "Nothing was exported. {}",
            problems.join(" ")
        )));
    }
    for problem in problems {
        warn!("{problem}");
    }
    let dir = folder.to_path_buf();
    let about = units.about();
    match about.is_warning {
        true => warn!("{}", about.text),
        false => info!("{}", about.text),
    }
    Ok(Exported::Files {
        dir,
        files,
        about_size: Some(about.text),
    })
}

/// The mesh of the surface in `read`.
async fn mesh(read: &ReadBack) -> Result<TriangleMesh, UserError> {
    match &read.exact {
        None => Ok(surface_nets(&Field::sparse(&read.field))),
        Some(exact) => (exact.mesh(&read.field).await).map_err(|error| {
            UserError::new(format!(
                "The mesh with sharp edges could not be made: {error}."
            ))
        }),
    }
}
