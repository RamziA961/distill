//! Writes the result as a mesh, as STL, OBJ or glTF.

use std::path::Path;

use bevy::{
    math::UVec3,
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_core::{
    Field, LengthUnit, ModelUnit, SdfGrid, TriangleMesh,
    object::{KindFile, Operation, StepFile},
    surface_nets_with_cells,
};
use distill_protocol::MeshFormat;

use super::{Exported, ReadBack, cannot_write, units::MeshUnits};
use crate::{error::UserError, files::Writer};

/// SPIKE: what it takes to also write `<name>-exact`, whose vertices are moved onto the surface
/// that the scripts describe.
pub(super) struct Exact {
    pub device: RenderDevice,
    pub queue: RenderQueue,
    pub model_unit: Option<ModelUnit>,
    /// Whether the object starts without a mesh.
    pub blank: bool,
    pub steps: Vec<StepFile>,
}

impl Exact {
    fn refined(
        &self,
        grid: &SdfGrid,
        mesh: &TriangleMesh,
        cells: &[UVec3],
    ) -> Result<[TriangleMesh; 2], String> {
        if !self.blank {
            return Err("the object starts from a mesh".into());
        }
        let mut scripts = Vec::new();
        for step in self.steps.iter().filter(|step| step.enabled) {
            match &step.kind {
                KindFile::Script(script) => scripts.push(script.text.clone()),
                // The vertices come from the grid, where the crumbs are gone already.
                KindFile::BuiltIn(step) if step.operation() == Operation::RemoveCrumbs => {}
                KindFile::BuiltIn(step) => {
                    return Err(format!("it has a {} step", step.operation().name()));
                }
            }
        }
        let device = self.device.wgpu_device();
        let (exact, dual, report) = distill_gpu::refine_mesh(
            device,
            &self.queue,
            grid,
            self.model_unit,
            &scripts,
            mesh,
            cells,
        )?;
        info!("Exact export, voxel {}: {report:#?}", grid.voxel_size);
        Ok([exact, dual])
    }
}

/// Turns each of `fields` into a mesh with its numbers in `units`, and writes it into `folder`
/// under its name, in the given `format`.
pub(super) fn write_meshes(
    folder: &Path,
    writer: &mut Writer,
    format: MeshFormat,
    units: MeshUnits,
    fields: impl Iterator<Item = (ReadBack, String)>,
    exact: Option<&Exact>,
) -> Result<Exported, UserError> {
    let fields: Vec<(ReadBack, String)> = fields.collect();
    let path = |name: &str| folder.join(format!("{name}.{}", format.extension()));
    writer.claim(fields.iter().flat_map(|(_, name)| {
        let suffixes: &[&str] = if exact.is_some() {
            &["", "-exact", "-dual"]
        } else {
            &[""]
        };
        suffixes
            .iter()
            .map(|suffix| path(&format!("{name}{suffix}")))
            .collect::<Vec<_>>()
    }))?;
    let mut files = Vec::new();
    let mut problems = Vec::new();
    let mut meshes = Vec::new();
    for ((entity, read), name) in fields {
        let (mesh, cells) = surface_nets_with_cells(&Field::sparse(&read));
        let refined = exact
            .filter(|_| !mesh.is_empty())
            .map(|exact| exact.refined(&read.grid(), &mesh, &cells));
        match refined {
            Some(Ok([exact, dual])) => {
                meshes.push((entity, exact, format!("{name}-exact")));
                meshes.push((entity, dual, format!("{name}-dual")));
            }
            Some(Err(why)) => problems.push(format!("No exact mesh for {name}: {why}")),
            None => {}
        }
        meshes.push((entity, mesh, name));
    }
    for (entity, mesh, name) in meshes {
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
                    "Exported entity {entity:?} to {}",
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
