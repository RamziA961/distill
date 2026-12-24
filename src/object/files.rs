//! Opening an object file or a mesh in place of the open object, and saving it: for the file
//! commands, and for the window's dialogs.

use std::path::{Path, PathBuf};

use bevy::{ecs::system::SystemParam, prelude::*};
use distill_bevy::{BvhTargetMarker, Pipeline, ScriptSource, SdfPipeline, VoxelizeTargetMarker};

use super::{
    OpenObject,
    file::{self, MeshFile, OBJECT_EXTENSION, ObjectError, ObjectFile},
    file_name,
};
use crate::{
    command::{Command, CommandError, Outcome},
    editor::Editor,
};

/// What the editor's buttons, its keys or closing the window ask of the object, before the
/// path is picked and unsaved changes are asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileCommand {
    Open,
    ImportMesh,
    Save,
    SaveAs,
    Quit,
}

/// What replacing the open object and saving it touch.
#[derive(SystemParam)]
pub struct Models<'w, 's> {
    commands: Commands<'w, 's>,
    meshes: ResMut<'w, Assets<Mesh>>,
    /// Used to draw the source mesh, with the `distill-dev` feature.
    #[cfg_attr(not(feature = "distill-dev"), allow(dead_code))]
    materials: ResMut<'w, Assets<StandardMaterial>>,
    pipelines: ResMut<'w, Assets<Pipeline>>,
    sources: ResMut<'w, Assets<ScriptSource>>,
    /// Absent without a window.
    editor: Option<ResMut<'w, Editor>>,
}

impl Models<'_, '_> {
    /// Whether `object` has changes not saved.
    pub(super) fn unsaved(&self, object: &OpenObject) -> bool {
        object.unsaved(&self.pipelines, &self.sources)
    }

    /// Puts in edits still settling in the editor, as they are part of what is saved, or
    /// lost.
    pub(super) fn flush_editor(&mut self) {
        if let Some(editor) = self.editor.as_mut() {
            editor.flush(&mut self.sources);
        }
    }

    /// Opens the object file or imports the mesh at `path`, in place of `old`.
    pub(super) fn load(
        &mut self,
        command: FileCommand,
        path: &Path,
        old: Option<&OpenObject>,
    ) -> Result<(), ObjectError> {
        let bytes = std::fs::read(path)?;
        let (object_path, file) = if command == FileCommand::Open {
            let text = String::from_utf8(bytes).map_err(|_| ObjectError::NotText)?;
            (Some(path.to_path_buf()), ObjectFile::read(&text)?)
        } else {
            (None, ObjectFile::new(MeshFile::obj(bytes)?, Vec::new()))
        };
        let mesh = file.mesh.to_mesh()?;
        let (placement, longest) = place(&mesh);

        if let Some(old) = old {
            self.commands.entity(old.model).despawn();
        }
        let pipeline = self
            .pipelines
            .add(file::pipeline_of(&file.steps, &mut self.sources));
        let mesh = self.meshes.add(mesh);
        // The model's entity holds the mesh it is made from, but only its result, a child,
        // is drawn there.
        let model = self
            .commands
            .spawn((
                VoxelizeTargetMarker,
                SdfPipeline::new(pipeline.clone()),
                BvhTargetMarker,
                Mesh3d(mesh.clone()),
                placement,
                Visibility::Hidden,
            ))
            .id();
        #[cfg(feature = "distill-dev")]
        self.commands.spawn((
            ChildOf(model),
            SourceView,
            Mesh3d(mesh),
            MeshMaterial3d(self.materials.add(StandardMaterial {
                base_color: Color::linear_rgba(1.0, 0.0, 0.0, 1.0),
                ..default()
            })),
            bevy::pbr::wireframe::Wireframe,
            Transform::from_translation(-Vec3::Z * SOURCE_APART * longest),
            Visibility::Visible,
        ));
        #[cfg(not(feature = "distill-dev"))]
        let _ = longest;
        if let Some(editor) = self.editor.as_mut() {
            editor.object_replaced();
        }
        self.commands.insert_resource(OpenObject {
            path: object_path,
            name: file_name(path),
            mesh: file.mesh,
            pipeline,
            saved: file.steps,
            model,
        });
        Ok(())
    }
}

/// How large a model is shown, in world units along its longest side, whatever its own
/// units. Only its transform is scaled: its grid, its scripts and its exports keep the
/// mesh's units.
const SHOWN_SIZE: f32 = 2.0;

/// How far the source mesh is drawn from the result, along -Z, in lengths of its longest
/// side: far enough that a result grown by a turn about the middle stays clear of it.
#[cfg(feature = "distill-dev")]
const SOURCE_APART: f32 = 1.5;

/// The source mesh drawn for comparison, out of the result's way, only with the
/// `distill-dev` feature: a child of the model's entity, which is not drawn itself.
#[cfg_attr(
    not(feature = "distill-dev"),
    allow(dead_code, reason = "drawn with the distill-dev feature")
)]
#[derive(Component)]
pub(crate) struct SourceView;

/// Scales `mesh` to [`SHOWN_SIZE`] and puts its middle on the origin, where its result is
/// drawn, and gives its longest side in its own units.
fn place(mesh: &Mesh) -> (Transform, f32) {
    let Some(positions) = mesh
        .attribute(Mesh::ATTRIBUTE_POSITION)
        .and_then(|positions| positions.as_float3())
        .filter(|positions| !positions.is_empty())
    else {
        return (Transform::default(), 0.0);
    };
    let (min, max) = positions
        .iter()
        .map(|&p| Vec3::from(p))
        .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(min, max), p| {
            (min.min(p), max.max(p))
        });
    let longest = (max - min).max_element();
    let scale = if longest > 0.0 {
        SHOWN_SIZE / longest
    } else {
        1.0
    };
    let middle = (min + max) / 2.0 * scale;
    let placement = Transform::from_translation(-middle).with_scale(Vec3::splat(scale));
    (placement, longest)
}

/// Whether `path` is named as an object file, rather than a mesh.
pub(crate) fn is_object_file(path: &Path) -> bool {
    path.to_string_lossy().ends_with(OBJECT_EXTENSION)
}

/// Why `command` failed at `path`, as the user is told it.
pub(super) fn failure(command: FileCommand, path: &Path, error: &ObjectError) -> String {
    let verb = match command {
        FileCommand::Open => "open",
        FileCommand::ImportMesh => "import",
        _ => "save",
    };
    format!("Could not {verb} {}: {error}", path.display())
}

/// Carries out the open, import and save commands.
pub fn run_file_command(
    In(command): In<Command>,
    mut object: Option<ResMut<OpenObject>>,
    mut models: Models,
) -> Result<Outcome, CommandError> {
    models.flush_editor();
    let (file_command, path, discard_unsaved) = match command {
        Command::Open {
            path,
            discard_unsaved,
        } => (FileCommand::Open, path, discard_unsaved),
        Command::Import {
            path,
            discard_unsaved,
        } => (FileCommand::ImportMesh, path, discard_unsaved),
        Command::Save { path } => return save(object.as_deref_mut(), path, &models),
        _ => return Err(CommandError::new("Not a file command.")),
    };
    if !discard_unsaved
        && let Some(object) = object.as_deref()
        && models.unsaved(object)
    {
        return Err(CommandError::new(format!(
            "{} has unsaved changes: save it first, or discard them.",
            object.name
        )));
    }
    models
        .load(file_command, &path, object.as_deref())
        .map_err(|error| CommandError::new(failure(file_command, &path, &error)))?;
    Ok(Outcome::Done)
}

/// Saves `object` at `path`, given the object file's extension if it lacks it, or where it
/// was last saved.
pub(super) fn save(
    object: Option<&mut OpenObject>,
    path: Option<PathBuf>,
    models: &Models,
) -> Result<Outcome, CommandError> {
    let object = object.ok_or_else(|| CommandError::new("No object is open."))?;
    let mut path = path.or_else(|| object.path.clone()).ok_or_else(|| {
        CommandError::new(format!(
            "{} has not been saved yet: give a path to save it at.",
            object.name
        ))
    })?;
    if !is_object_file(&path) {
        path.as_mut_os_string().push(format!(".{OBJECT_EXTENSION}"));
    }
    object
        .save(path.clone(), &models.pipelines, &models.sources)
        .map_err(|error| CommandError::new(failure(FileCommand::Save, &path, &error)))?;
    Ok(Outcome::Saved { path })
}
