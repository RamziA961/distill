//! Writes computed SDFs out of the app: meshes, and PNG slices for a resin 3D printer, for
//! the export commands. Unless given a folder, each export writes into a new numbered
//! folder in `temp/`, under the folder the app runs in, so nothing written before is
//! overwritten. The Export panel asks for the folder first.

use std::path::{Path, PathBuf};

use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
    tasks::block_on,
};
use distill_bevy::{FieldAt, PendingSparseRead, ReadbackError, SdfData};
use distill_core::{Field, SparseField};
use distill_protocol::{MeshFormat, SliceKind};

use crate::{
    command::{CommandError, Outcome},
    files::{Folder, Pack},
    object::OpenObject,
};

mod export;
mod panel;
mod snapshot;

use snapshot::SlicesIn;

pub use panel::{ExportPanel, ExportPanelPlugin, place_panel};

/// What to name an export's files: `name` if given, else the open object's name, checked to
/// be a file name and not a path. With several SDFs, each after the first is numbered.
fn export_names(
    name: Option<String>,
    object: Option<&str>,
    count: usize,
) -> Result<Vec<String>, CommandError> {
    let name = match name {
        Some(name) => {
            let name = name.trim().to_string();
            if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
                return Err(CommandError::new(format!(
                    "\"{name}\" is not a file name: the name is the files' name without a folder."
                )));
            }
            name
        }
        None => object.unwrap_or("model").to_string(),
    };
    Ok((0..count)
        .map(|index| match index {
            0 => name.clone(),
            _ => format!("{name}-{}", index + 1),
        })
        .collect())
}

/// What to export, and where to.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportRequest {
    /// The folder to write into, or a new one in `temp/`.
    pub dir: Option<PathBuf>,
    /// The files' name, or the object's.
    pub name: Option<String>,
    pub kind: ExportKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportKind {
    /// The surface as a mesh, in this format or each there is.
    Mesh(Option<MeshFormat>),
    /// An image for each of the grid's layers.
    Slices(SliceKind, SlicesAs),
}

/// How slices are written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlicesAs {
    /// Together in one file, called this or after the model: a zip, or the image if there is
    /// only one.
    OneFile(Option<String>),
    /// Each as a file of its own.
    Files,
}

/// An export under way: its fields' copies on their way back from the GPU. Once they are
/// here the open object is needed no more, and the rest can be done on any thread.
struct Exporting {
    request: ExportRequest,
    object: Option<String>,
    copies: Vec<(Entity, PendingSparseRead)>,
    /// Why others are left out.
    problems: Vec<String>,
}

/// Starts exporting every computed SDF as `request` asks, without waiting for the GPU.
fn start_export(world: &mut World, request: ExportRequest) -> Result<Exporting, CommandError> {
    world
        .run_system_cached_with(copy_fields, request)
        .map_err(|error| CommandError::new(format!("The export could not start: {error}")))
}

fn copy_fields(
    In(request): In<ExportRequest>,
    object: Option<Res<OpenObject>>,
    sdfs: Query<(Entity, &SdfData)>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) -> Exporting {
    let mut copies = Vec::new();
    let mut problems = Vec::new();
    for (entity, sdf) in sdfs.iter() {
        match sdf.start_read_back_at(FieldAt::Result, &device, &queue) {
            None => problems.push(format!("{entity} is not computed yet.")),
            Some(copy) => copies.push((entity, copy)),
        }
    }
    Exporting {
        request,
        object: object.map(|object| object.export_name().to_string()),
        copies,
        problems,
    }
}

/// Exports as `request` asks, waiting for the GPU: for the command line and the control
/// server, which answer once it is done.
pub fn export(world: &mut World, request: ExportRequest) -> Result<Outcome, CommandError> {
    let exporting = start_export(world, request)?;
    let device = world.resource::<RenderDevice>().wgpu_device();
    block_on(exporting.finish(|copy| copy.wait(device)))
}

impl Exporting {
    /// Whether the fields are here, without waiting for them.
    fn is_ready(&self, device: &RenderDevice) -> Result<bool, CommandError> {
        for (entity, copy) in &self.copies {
            let ready = copy.is_ready(device.wgpu_device());
            if !ready.map_err(|error| cannot_read(*entity, &error))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Writes the files, answering with what was written.
    ///
    /// # Panics
    ///
    /// Before [`Self::is_ready`] says so.
    async fn write(self) -> Result<Outcome, CommandError> {
        self.finish(PendingSparseRead::finish).await
    }

    /// As [`Self::write`], with each field had from its copy by `read`.
    async fn finish(
        self,
        read: impl Fn(PendingSparseRead) -> Result<SparseField, ReadbackError>,
    ) -> Result<Outcome, CommandError> {
        let Self {
            request: ExportRequest { dir, name, kind },
            object,
            copies,
            problems,
        } = self;
        let fields = fields(copies, problems, read)?;
        let names = export_names(name, object.as_deref(), fields.len())?;
        let name = names[0].clone();
        let fields = fields.into_iter().zip(names);
        match kind {
            ExportKind::Mesh(format) => {
                export::write_meshes(output_dir(dir, "export")?, format, fields)
            }
            ExportKind::Slices(kind, written_as) => {
                let folder = output_dir(dir, "snapshot")?;
                let into = match written_as {
                    SlicesAs::Files => SlicesIn::Folder(folder),
                    SlicesAs::OneFile(file) => {
                        let file = file.unwrap_or_else(|| snapshot::file_name(&name, kind));
                        SlicesIn::File(folder.path().join(file), Pack::default())
                    }
                };
                snapshot::write_slices(into, kind, fields).await
            }
        }
    }
}

fn cannot_read(entity: Entity, error: &ReadbackError) -> CommandError {
    CommandError::new(format!("Cannot read the SDF of {entity}: {error}"))
}

fn cannot_write(path: &Path, error: &std::io::Error) -> CommandError {
    CommandError::new(format!("Cannot write {}: {error}", path.display()))
}

/// An SDF's entity and its field, read back from the GPU.
type ReadBack = (Entity, SparseField);

/// The field `read` has from each of `copies`. Refused if none can be read, or there is
/// nothing in any.
fn fields(
    copies: Vec<(Entity, PendingSparseRead)>,
    mut problems: Vec<String>,
    read: impl Fn(PendingSparseRead) -> Result<SparseField, ReadbackError>,
) -> Result<Vec<ReadBack>, CommandError> {
    let mut fields = Vec::new();
    for (entity, copy) in copies {
        match read(copy) {
            Err(ReadbackError::NotWhole) => problems.push(format!(
                "{entity}'s steps are still being run again; try once they settle."
            )),
            Err(error) => problems.push(cannot_read(entity, &error).to_string()),
            Ok(field) => fields.push((entity, field)),
        }
    }
    if fields.is_empty() {
        let why = if problems.is_empty() {
            "Nothing to export: no object is open.".to_string()
        } else {
            format!("Nothing to export. {}", problems.join(" "))
        };
        return Err(CommandError::new(why));
    }
    for problem in problems {
        warn!("{problem}");
    }
    let empty = |field: &SparseField| {
        let field = Field::sparse(field);
        field.extent(&field.grid.bounds()).is_none()
    };
    if fields.iter().all(|(_, field)| empty(field)) {
        return Err(CommandError::new(
            "Nothing to export: the result has no solid in it.",
        ));
    }
    Ok(fields)
}

/// `dir`, made if it is not there, or else a new folder in `temp/` for `kind`.
fn output_dir(dir: Option<PathBuf>, kind: &str) -> Result<Folder, CommandError> {
    let made = match dir {
        Some(dir) => Ok(dir),
        None => new_output_dir(kind),
    };
    made.and_then(Folder::create)
        .map_err(|error| CommandError::new(format!("Cannot make the folder to write to: {error}")))
}

/// A new folder for one press's output, such as `temp/snapshot-003`: the first number not
/// yet taken by `kind`. `temp/` is in the folder the app runs in.
pub(crate) fn new_output_dir(kind: &str) -> std::io::Result<PathBuf> {
    new_numbered_dir(Path::new("temp"), kind)
}

fn new_numbered_dir(parent: &Path, kind: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(parent)?;
    for number in 1.. {
        let dir = parent.join(format!("{kind}-{number:03}"));
        // Creating it, rather than checking first, also claims it.
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    unreachable!("some number is free")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_takes_the_name_given_or_the_objects_numbering_any_after_the_first() {
        assert_eq!(export_names(None, None, 1).unwrap(), ["model"]);
        assert_eq!(
            export_names(Some(" bust ".into()), None, 2).unwrap(),
            ["bust", "bust-2"]
        );
        for name in ["", " ", ".", "..", "out/bust", "out\\bust"] {
            assert!(export_names(Some(name.into()), None, 1).is_err(), "{name}");
        }
    }

    #[test]
    fn each_press_gets_a_folder_of_its_own() {
        let parent = std::env::temp_dir().join(format!("distill-output-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&parent);
        let first = new_numbered_dir(&parent, "snapshot").unwrap();
        let second = new_numbered_dir(&parent, "snapshot").unwrap();
        let export = new_numbered_dir(&parent, "export").unwrap();
        assert_eq!(first, parent.join("snapshot-001"));
        assert_eq!(second, parent.join("snapshot-002"));
        assert_eq!(export, parent.join("export-001"));
        std::fs::remove_dir_all(&parent).unwrap();
    }
}
