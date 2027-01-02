//! Writes the result as a mesh, as STL, OBJ or glTF.

use std::path::Path;

use bevy::{prelude::*, tasks::futures_lite::future::or};
use distill_core::{Field, LengthUnit, MeshCheck, TriangleMesh, parallel, surface_nets};
use distill_protocol::{MeshFormat, MeshReport};

use super::{Exported, ReadBack, cannot_write, stop::Stop, units::MeshUnits};
use crate::{error::UserError, files::Writer};

/// Turns each of `fields` into a mesh with its numbers in `units`, and writes it into `folder`
/// under its name, in the given `format`. A mesh with sharp edges can be stopped with `stop`
/// while it is being made.
pub(super) async fn write_meshes(
    folder: &Path,
    writer: &mut Writer,
    format: MeshFormat,
    units: MeshUnits,
    fields: impl Iterator<Item = (ReadBack, String)>,
    stop: &Stop,
) -> Result<Exported, UserError> {
    let fields: Vec<(ReadBack, String)> = fields.collect();
    let path = |name: &str| folder.join(format!("{name}.{}", format.extension()));
    writer.claim(fields.iter().map(|(_, name)| path(name)))?;
    let mut files = Vec::new();
    let mut problems = Vec::new();
    let mut meshes = Vec::new();
    for (read, name) in fields {
        let making = mesh(&read);
        let mesh = match &read.exact {
            Some(_) => or(making, async { Err(stop.asked().await) }).await?,
            None => making.await?,
        };
        let mesh = mesh.scaled(units.scale());
        if mesh.is_empty() {
            problems.push(format!("The result has no surface to write as {name}."));
            continue;
        }
        let path = path(&name);
        let write = |out: &mut dyn std::io::Write| match format {
            MeshFormat::Stl => mesh.write_stl(out),
            MeshFormat::Obj => {
                // Programs skip this comment, but it tells people the unit.
                let unit = units.unit().map_or("model units", LengthUnit::name);
                writeln!(out, "# Exported by distill, in {unit}")?;
                mesh.write_obj(out)
            }
            MeshFormat::Gltf => mesh.write_glb(out),
        };
        let (written, report) =
            parallel::both_with_pauses(|| writer.write(&path, write), check_mesh(&mesh)).await;
        match written {
            Ok(_) => {
                info!(
                    vertices = mesh.positions.len(),
                    triangles = mesh.triangles.len(),
                    "Exported entity {:?} to {}",
                    read.entity,
                    path.display()
                );
                if let Some(warning) = not_solid(&report) {
                    warn!("{name}: {warning}");
                }
                meshes.push(report);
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
        meshes,
    })
}

/// Counts what is wrong with `mesh`.
pub async fn check_mesh(mesh: &TriangleMesh) -> MeshReport {
    let check = MeshCheck::of(mesh).await;
    MeshReport {
        solid: check.is_solid(),
        triangles: mesh.triangles.len(),
        parts: check.parts,
        open_edges: check.open_edges.len(),
        crowded_edges: check.crowded_edges.len(),
        turned_edges: check.turned_edges.len(),
        crossings: check.crossings.len(),
        folds: check.folds.len(),
        slivers: check.slivers.len(),
    }
}

/// Says what is wrong with a mesh, as sentences for the user, if `report` says that it does not
/// enclose a solid everywhere. Folds and slivers are left out. Nearly every mesh with sharp edges
/// has some, and it is still clear what is inside.
pub fn not_solid(report: &MeshReport) -> Option<String> {
    if report.solid {
        return None;
    }
    let found = [
        (report.open_edges, "edges around holes"),
        (report.crowded_edges, "edges with more than two triangles"),
        (report.turned_edges, "edges where a triangle faces inwards"),
        (
            report.crossings,
            "pairs of triangles that cut through each other",
        ),
    ];
    let found = found
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, what)| format!("{what}: {count}"))
        .collect::<Vec<_>>();
    Some(format!(
        "The mesh is not a clean solid everywhere. It has {}. A slicer or a CAD \
         program may have to repair it.",
        found.join(", ")
    ))
}

/// The mesh of the surface in `read`.
pub(super) async fn mesh(read: &ReadBack) -> Result<TriangleMesh, UserError> {
    match &read.exact {
        None => Ok(surface_nets(&Field::sparse(&read.field)).await),
        Some(exact) => (exact.mesh(&read.field).await).map_err(|error| {
            UserError::new(format!(
                "The mesh with sharp edges could not be made: {error}."
            ))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_mesh_that_is_not_solid_is_spoken_of() {
        let mut report = MeshReport {
            solid: true,
            folds: 1,
            slivers: 1,
            ..MeshReport::default()
        };
        assert_eq!(not_solid(&report), None);
        report.solid = false;
        report.open_edges = 3;
        report.turned_edges = 1;
        report.crossings = 2;
        let said = not_solid(&report).unwrap();
        let found = "edges around holes: 3, edges where a triangle faces inwards: 1, \
                     pairs of triangles that cut through each other: 2.";
        assert!(said.contains(found), "{said}");
    }
}
