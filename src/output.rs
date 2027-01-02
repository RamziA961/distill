//! Exports the model, as a mesh or as PNG slices, with one image for each layer.
//!
//! Unless it is given a folder, each export writes into a new numbered folder in `temp/`, in the
//! folder in which the app runs, so that no earlier files are overwritten. The Export panel asks
//! for the folder first.

use std::{
    fmt::Display,
    path::{Path, PathBuf},
};

use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
    tasks::block_on,
};
use distill_bevy::{
    ExactMesher, FieldAt, FieldSource, NotExact, Pipeline, PipelineStatus, SdfData, SdfPipeline,
};
use distill_core::{Field, ModelUnit, SparseField};
use distill_gpu::{PendingSparseRead, ReadbackError};
use distill_protocol::{MeshFormat, MeshReport, SliceKind};

use crate::{
    error::UserError,
    files::{self, Pack, Writer},
    object::{OpenObject, refuse_broken},
};

mod background;
mod export;
mod for_agents;
pub mod snapshot;
mod solid;
mod stop;
pub mod units;

pub use background::{Background, Finished};
pub use export::{check_mesh, not_solid};
#[cfg(not(target_family = "wasm"))]
pub use for_agents::AgentExports;
pub use for_agents::{AgentExportsPlugin, start_for_agent};
use snapshot::SlicesIn;
pub use solid::Examined;
use stop::Stop;
use units::MeshUnits;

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
        /// voxels. This does not work for imported meshes or with built-in steps, which only exist as
        /// voxels.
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
        /// How sound each mesh is, in the order of `files`.
        meshes: Vec<MeshReport>,
    },
    /// This many slices, each as a separate file in the folder `dir`.
    Slices { dir: PathBuf, count: usize },
}

/// The results of the open object on their way from the GPU. Once they have arrived, the open object
/// is not needed any more, and the rest can be done on any thread.
struct Copies {
    fields: Vec<FieldCopy>,
    /// Why other SDFs are left out.
    problems: Vec<String>,
}

/// What an export needs to know, apart from the fields, to write its files.
struct Exporting {
    request: ExportRequest,
    object: Option<String>,
    model_unit: Option<ModelUnit>,
}

/// A field on its way from the GPU.
struct FieldCopy {
    entity: Entity,
    field: PendingSparseRead,
    /// What knows the exact surface, if the mesh should have sharp edges or the solid is wanted.
    exact: Option<ExactMesher>,
}

/// What needs the exact surface of a model, and not only its field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExactFor {
    SharpEdges,
    Solid,
}

/// Starts to export every computed SDF as `request` asks, without waiting for the GPU.
fn start_export(
    world: &mut World,
    request: ExportRequest,
) -> Result<(Copies, Exporting), UserError> {
    let sharp_edges = matches!(
        request.kind,
        ExportKind::Mesh {
            sharp_edges: true,
            ..
        }
    );
    let copies = start_copies(world, sharp_edges.then_some(ExactFor::SharpEdges))?;
    let object = world.get_resource::<OpenObject>();
    let exporting = Exporting {
        request,
        model_unit: object.and_then(OpenObject::model_unit),
        object: object.map(|object| object.export_name().to_string()),
    };
    Ok((copies, exporting))
}

/// Fails if a step of a model is broken.
fn refuse_broken_models(
    models: Query<(&SdfPipeline, &PipelineStatus)>,
    pipelines: Res<Assets<Pipeline>>,
) -> Result<(), UserError> {
    for (pipeline, status) in &models {
        if let Some(pipeline) = pipelines.get(&pipeline.pipeline) {
            refuse_broken(status, &pipeline.steps)?;
        }
    }
    Ok(())
}

/// Starts to copy every computed SDF from the GPU, without waiting for it. If something
/// needs the exact surface too, also gets what knows it, and fails if the model has none. Also fails
/// if a step is broken, as the model is then not what the steps make.
fn start_copies(world: &mut World, exact: Option<ExactFor>) -> Result<Copies, UserError> {
    let cannot_start =
        |error: &dyn Display| UserError::new(format!("The result could not be read: {error}"));
    let broken = world.run_system_cached(refuse_broken_models);
    broken.map_err(|error| cannot_start(&error))??;
    let copies = world.run_system_cached_with(copy_fields, exact);
    copies.map_err(|error| cannot_start(&error))?
}

fn copy_fields(
    In(wanted): In<Option<ExactFor>>,
    sdfs: Query<(Entity, &SdfData, &FieldSource, &SdfPipeline)>,
    pipelines: Res<Assets<Pipeline>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) -> Result<Copies, UserError> {
    let mut fields = Vec::new();
    let mut problems = Vec::new();
    for (entity, sdf, source, pipeline) in sdfs.iter() {
        let Some(field) = sdf.start_read_back_at(FieldAt::Result, &device, &queue) else {
            problems.push("The model is not computed yet.".to_string());
            continue;
        };
        let exact = match wanted {
            Some(wanted) => {
                let pipeline = pipelines.get(&pipeline.pipeline);
                let mesher = sdf.exact_mesher(source, &device, &queue);
                Some(mesher.map_err(|error| cannot_be_exact(&error, pipeline, wanted))?)
            }
            None => None,
        };
        fields.push(FieldCopy {
            entity,
            field,
            exact,
        });
    }
    Ok(Copies { fields, problems })
}

/// Says why a model has no exact surface, and names the step of its `pipeline` that prevents it.
fn cannot_be_exact(error: &NotExact, pipeline: Option<&Pipeline>, wanted: ExactFor) -> UserError {
    let why = match error {
        NotExact::Step { step, why } => {
            let step = match pipeline.and_then(|pipeline| pipeline.steps.get(*step)) {
                Some(named) => named.numbered(*step),
                None => (step + 1).to_string(),
            };
            format!("step {step} {why}")
        }
        error => error.to_string(),
    };
    UserError::new(match wanted {
        ExactFor::SharpEdges => format!(
            "This model cannot be exported with sharp edges: {why}. Use the standard mesh instead."
        ),
        ExactFor::Solid => format!(
            "This model cannot become a solid: {why}. A solid can only be made from scripts."
        ),
    })
}

/// Exports as `request` asks, and waits for the GPU. This is for the command line, which has
/// nothing else to do until the export is done.
pub fn export(world: &mut World, request: ExportRequest) -> Result<Exported, UserError> {
    let (copies, exporting) = start_export(world, request)?;
    let device = world.resource::<RenderDevice>().wgpu_device();
    let fields = block_on(copies.read(async |copy| copy.wait(device)))?;
    block_on(exporting.write(fields, &mut Writer::of_user(), &Stop::default()))
}

impl Copies {
    /// Whether the fields have arrived. This does not wait for them.
    fn is_ready(&self, device: &RenderDevice) -> Result<bool, UserError> {
        for copy in &self.fields {
            let ready = copy.field.is_ready(device.wgpu_device());
            if !ready.map_err(|error| cannot_read(copy.entity, &error))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The fields, each as `read` gets it from its copy. That either waits for it, or is only used once
    /// [`Self::is_ready`] has returned true. Fails if none can be read, or if all of them are empty.
    async fn read<Read: Future<Output = Result<SparseField, ReadbackError>>>(
        self,
        read: impl Fn(PendingSparseRead) -> Read,
    ) -> Result<Vec<ReadBack>, UserError> {
        let mut problems = self.problems;
        let mut fields = Vec::new();
        for copy in self.fields {
            let entity = copy.entity;
            match read(copy.field).await {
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
            let why = match problems.is_empty() {
                true => "No object is open.".to_string(),
                false => problems.join(" "),
            };
            return Err(UserError::new(why));
        }
        for problem in problems {
            warn!("{problem}");
        }
        let has_solid = |read: &ReadBack| Field::sparse(&read.field).has_solid();
        if !fields.iter().any(has_solid) {
            return Err(UserError::new(
                "The result is empty: there is nothing inside its surface.",
            ));
        }
        Ok(fields)
    }
}

impl Exporting {
    /// Makes the files from `fields` and writes them. Returns what was written.
    async fn write(
        self,
        fields: Vec<ReadBack>,
        writer: &mut Writer,
        stop: &Stop,
    ) -> Result<Exported, UserError> {
        let Self {
            request: ExportRequest { dir, name, kind },
            object,
            model_unit,
        } = self;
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
                export::write_meshes(&folder, writer, format, units, fields, stop).await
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
    /// What knows the exact surface, if the mesh should have sharp edges or the solid is wanted.
    exact: Option<ExactMesher>,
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
