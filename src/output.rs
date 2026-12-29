//! Exports the model, as a mesh or as PNG slices, with one image for each layer.
//!
//! Unless it is given a folder, each export writes into a new numbered folder in `temp/`, in the
//! folder in which the app runs, so that no earlier files are overwritten. The Export panel asks
//! for the folder first.

use std::path::{Path, PathBuf};

use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
    tasks::block_on,
};
use distill_bevy::{ExactMesher, FieldAt, FieldSource, NotExact, Pipeline, SdfData, SdfPipeline};
use distill_core::{Field, ModelUnit, SparseField};
use distill_gpu::{ExactError, PendingSparseRead, ReadbackError};
use distill_protocol::{MeshFormat, SliceKind};

use crate::{
    error::UserError,
    files::{self, Marks, Pack, Writer},
    object::{Actor, OpenObject},
};

mod export;
pub mod snapshot;
pub mod units;

use snapshot::SlicesIn;
use units::MeshUnits;

/// Whether meshes with sharp edges are offered. They do not work for every object yet, so only
/// developer builds have them. A browser cannot make them, as it cannot wait for the GPU.
pub const OFFERS_SHARP_EDGES: bool =
    cfg!(all(feature = "distill-dev", not(target_family = "wasm")));

/// The names for the files of an export. This is `name` if given, or else the name of the open
/// object. It must be a file name, and not a path. If there are several SDFs, all after the
/// first get a number.
fn export_names(
    name: Option<String>,
    object: Option<&str>,
    count: usize,
) -> Result<Vec<String>, UserError> {
    let name = match name {
        Some(name) => {
            let name = name.trim().to_string();
            if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
                return Err(UserError::new(format!(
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
    /// The folder to write into. If this is `None`, a new one is made in `temp/`.
    pub dir: Option<PathBuf>,
    /// The name of the files. If this is `None`, the name of the object is used.
    pub name: Option<String>,
    pub kind: ExportKind,
}

/// What an export writes: a mesh or images.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportKind {
    /// The surface as a mesh, in this format.
    Mesh {
        format: MeshFormat,
        /// Whether to keep its edges sharp, by making it from the scripts themselves instead of the
        /// voxels. Not every object allows this: see [`OFFERS_SHARP_EDGES`].
        sharp_edges: bool,
    },
    /// An image for each layer of the grid.
    Slices(SliceKind, SlicesAs),
}

/// How slices are written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlicesAs {
    /// All together in one file. This is a zip, or the image itself if there is only one. The
    /// name is either given here or based on the model's.
    OneFile(Option<String>),
    /// Each as a separate file.
    Files,
}

/// What an export wrote.
#[derive(Clone, Debug, PartialEq)]
pub enum Exported {
    /// Whole files in the folder `dir`: meshes, or slices that are all in one file.
    Files {
        dir: PathBuf,
        files: Vec<PathBuf>,
        /// The unit of the numbers in a mesh's file, as a sentence for the user.
        about_size: Option<String>,
    },
    /// This many slices, each as a separate file in the folder `dir`.
    Slices { dir: PathBuf, count: usize },
}

/// An export that is under way, while the copies of its fields are being read back from the GPU.
/// Once they have arrived, the open object is not needed any more, and the rest can be done on
/// any thread.
pub struct Exporting {
    request: ExportRequest,
    object: Option<String>,
    model_unit: Option<ModelUnit>,
    copies: Vec<FieldCopy>,
    /// Why other SDFs are left out.
    problems: Vec<String>,
}

/// A field on its way from the GPU.
struct FieldCopy {
    entity: Entity,
    field: PendingSparseRead,
    /// What makes the mesh, if its edges should be sharp.
    exact: Option<ExactMesher>,
}

/// Starts to export every computed SDF as `request` asks, without waiting for the GPU.
pub fn start_export(world: &mut World, request: ExportRequest) -> Result<Exporting, UserError> {
    world
        .run_system_cached_with(copy_fields, request)
        .map_err(|error| UserError::new(format!("The export could not start: {error}")))?
}

fn copy_fields(
    In(request): In<ExportRequest>,
    object: Option<Res<OpenObject>>,
    sdfs: Query<(Entity, &SdfData, &FieldSource, Option<&SdfPipeline>)>,
    pipelines: Res<Assets<Pipeline>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) -> Result<Exporting, UserError> {
    let sharp_edges = matches!(
        request.kind,
        ExportKind::Mesh {
            sharp_edges: true,
            ..
        }
    );
    if sharp_edges && !OFFERS_SHARP_EDGES {
        return Err(UserError::new(
            "This build of distill cannot make meshes with sharp edges.",
        ));
    }
    let mut copies = Vec::new();
    let mut problems = Vec::new();
    for (entity, sdf, source, pipeline) in sdfs.iter() {
        let Some(field) = sdf.start_read_back_at(FieldAt::Result, &device, &queue) else {
            problems.push(format!("{entity} is not computed yet."));
            continue;
        };
        let exact = if sharp_edges {
            let pipeline = pipeline.and_then(|pipeline| pipelines.get(&pipeline.pipeline));
            let mesher = sdf.exact_mesher(source, &device, &queue);
            Some(mesher.map_err(|error| cannot_be_exact(&error, pipeline))?)
        } else {
            None
        };
        copies.push(FieldCopy {
            entity,
            field,
            exact,
        });
    }
    Ok(Exporting {
        request,
        model_unit: object.as_ref().and_then(|object| object.model_unit()),
        object: object.map(|object| object.export_name().to_string()),
        copies,
        problems,
    })
}

/// Says why a model has no exact mesh, and names the step of its `pipeline` that prevents it.
fn cannot_be_exact(error: &NotExact, pipeline: Option<&Pipeline>) -> UserError {
    let name = |step: usize| match pipeline.and_then(|pipeline| pipeline.steps.get(step)) {
        Some(named) => named.numbered(step),
        None => (step + 1).to_string(),
    };
    let why = match error {
        NotExact::BuiltIn { step } => format!("step {} is built in, and not a script", name(*step)),
        NotExact::Steps(ExactError::TooManyReads { step }) => {
            format!("step {} reads the model at too many points", name(*step))
        }
        error => error.to_string(),
    };
    UserError::new(format!(
        "This model cannot be exported with sharp edges: {why}. Use the standard mesh instead."
    ))
}

/// The files that agents have exported from this window. They can export to them again without
/// asking, as long as nobody has changed them.
#[derive(Resource, Clone, Default)]
struct AgentExports(Marks);

/// Exports as `request` asks for `by`, and waits for the GPU. This is for the command line and
/// the control server, which only answer once the export is done.
pub fn export(
    world: &mut World,
    request: ExportRequest,
    by: Actor,
    overwrite: bool,
) -> Result<Exported, UserError> {
    let exporting = start_export(world, request)?;
    let known = world.get_resource_or_init::<AgentExports>().0.clone();
    let mut writer = Writer::of(by, overwrite, known);
    let device = world.resource::<RenderDevice>().wgpu_device();
    let exported = block_on(exporting.finish(&mut writer, |copy| copy.wait(device)));
    if by == Actor::Agent {
        let mut exports = world.resource_mut::<AgentExports>();
        exports.0.extend(writer.written());
    }
    exported
}

impl Exporting {
    /// Whether the fields have arrived. This does not wait for them.
    pub fn is_ready(&self, device: &RenderDevice) -> Result<bool, UserError> {
        for copy in &self.copies {
            let ready = copy.field.is_ready(device.wgpu_device());
            if !ready.map_err(|error| cannot_read(copy.entity, &error))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Writes the files, and returns what was written.
    ///
    /// # Panics
    ///
    /// Panics if [`Self::is_ready`] has not returned true yet.
    pub async fn write(self) -> Result<Exported, UserError> {
        let mut writer = Writer::of_user();
        self.finish(&mut writer, PendingSparseRead::finish).await
    }

    /// The same as [`Self::write`], but uses `read` to get each field from its copy.
    async fn finish(
        self,
        writer: &mut Writer,
        read: impl Fn(PendingSparseRead) -> Result<SparseField, ReadbackError>,
    ) -> Result<Exported, UserError> {
        let Self {
            request: ExportRequest { dir, name, kind },
            object,
            model_unit,
            copies,
            problems,
        } = self;
        let fields = fields(copies, problems, read)?;
        let names = export_names(name, object.as_deref(), fields.len())?;
        let name = names[0].clone();
        let fields = fields.into_iter().zip(names);
        match kind {
            ExportKind::Mesh {
                format,
                sharp_edges: _,
            } => {
                let units = MeshUnits::new(format, model_unit);
                let folder = output_dir(dir, "export")?;
                export::write_meshes(&folder, writer, format, units, fields).await
            }
            ExportKind::Slices(kind, written_as) => {
                let folder = output_dir(dir, "snapshot")?;
                let into = match written_as {
                    SlicesAs::Files => SlicesIn::Folder(folder),
                    SlicesAs::OneFile(file) => {
                        let file = file.unwrap_or_else(|| snapshot::file_name(&name, kind));
                        SlicesIn::File(folder.join(file), Pack::default())
                    }
                };
                snapshot::write_slices(into, writer, kind, fields).await
            }
        }
    }
}

fn cannot_read(entity: Entity, error: &ReadbackError) -> UserError {
    UserError::new(format!("Cannot read the SDF of {entity}: {error}"))
}

fn cannot_write(path: &Path, error: &std::io::Error) -> UserError {
    UserError::new(format!("Cannot write {}: {error}", path.display()))
}

/// A field that was read back from the GPU.
struct ReadBack {
    entity: Entity,
    field: SparseField,
    /// What makes the mesh, if its edges should be sharp.
    exact: Option<ExactMesher>,
}

/// The fields that `read` returns for `copies`. Fails if none can be read, or if all of them are
/// empty.
fn fields(
    copies: Vec<FieldCopy>,
    mut problems: Vec<String>,
    read: impl Fn(PendingSparseRead) -> Result<SparseField, ReadbackError>,
) -> Result<Vec<ReadBack>, UserError> {
    let mut fields = Vec::new();
    for copy in copies {
        let entity = copy.entity;
        match read(copy.field) {
            Err(ReadbackError::NotWhole) => problems.push(format!(
                "{entity}'s steps are still being run again; try once they settle."
            )),
            Err(error) => problems.push(cannot_read(entity, &error).to_string()),
            Ok(field) => fields.push(ReadBack {
                entity,
                field,
                exact: copy.exact,
            }),
        }
    }
    if fields.is_empty() {
        let why = if problems.is_empty() {
            "Nothing to export: no object is open.".to_string()
        } else {
            format!("Nothing to export. {}", problems.join(" "))
        };
        return Err(UserError::new(why));
    }
    for problem in problems {
        warn!("{problem}");
    }
    let empty = |field: &SparseField| {
        let field = Field::sparse(field);
        field.extent(&field.grid.bounds()).is_none()
    };
    if fields.iter().all(|read| empty(&read.field)) {
        return Err(UserError::new(
            "Nothing to export: the result has no solid in it.",
        ));
    }
    Ok(fields)
}

/// `dir`, which is created if it does not exist, or else a new folder in `temp/` for `kind`.
fn output_dir(dir: Option<PathBuf>, kind: &str) -> Result<PathBuf, UserError> {
    let made = match dir {
        Some(dir) => Ok(dir),
        None => new_output_dir(kind),
    };
    made.and_then(|dir| files::create_folder(&dir).map(|()| dir))
        .map_err(|error| UserError::new(format!("Cannot make the folder to write to: {error}")))
}

/// A new folder for the output of one export, such as `temp/snapshot-003`. It has the first
/// number that `kind` has not used yet. It is in the first of the folders for output in which the
/// app can write. The path is absolute, as who asked for it may run in another folder.
pub(crate) fn new_output_dir(kind: &str) -> std::io::Result<PathBuf> {
    #[cfg(not(target_family = "wasm"))]
    let places = distill_local::folders::output();
    #[cfg(target_family = "wasm")]
    let places: Vec<PathBuf> = Vec::new();
    let mut made = Err(std::io::ErrorKind::Unsupported.into());
    for place in places {
        made = new_numbered_dir(&place, kind);
        if made.is_ok() {
            break;
        }
    }
    made
}

fn new_numbered_dir(parent: &Path, kind: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(parent)?;
    for number in 1.. {
        let dir = parent.join(format!("{kind}-{number:03}"));
        // Create the folder without checking first, because this also reserves it.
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
