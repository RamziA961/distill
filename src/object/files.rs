//! Opening an object file, a mesh or a blank object in place of the open object, and saving
//! it: for the file commands, and for the window's dialogs.

use std::path::{Path, PathBuf};

use bevy::{camera::primitives::Aabb, ecs::system::SystemParam, prelude::*};
use distill_bevy::{
    BvhTargetMarker, FieldSource, Pipeline, ScriptSource, SdfPipeline, VoxelizeTargetMarker,
    WorkBox,
};

use super::{
    OpenObject,
    file::{self, OBJECT_EXTENSION, ObjectError, ObjectFile, Source, SourceFile},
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
    New,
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
    targets: Query<'w, 's, &'static SdfPipeline>,
    /// Absent without a window.
    editor: Option<ResMut<'w, Editor>>,
}

impl Models<'_, '_> {
    /// Whether `object` has changes not saved.
    pub(super) fn unsaved(&self, object: &OpenObject) -> bool {
        object.unsaved(&self.pipelines, &self.sources)
    }

    /// Puts edits still settling in the editor into `object`, as they are part of what is
    /// saved, or lost.
    pub(super) fn flush_editor(&mut self, object: Option<&mut OpenObject>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.flush(&mut self.sources);
        if let Some(object) = object
            && let Some(size) = editor.take_box_size(object.model)
            && let Err(error) = self.resize(object, size)
        {
            error!("Could not set the work box's size: {error}");
        }
    }

    /// Works on `object`, which has no mesh, in a box `size` model units a side, keeping its
    /// steps.
    fn resize(&mut self, object: &mut OpenObject, size: f32) -> Result<(), ObjectError> {
        let source = SourceFile::Blank { size };
        let loaded = source.load()?;
        let pipeline = self
            .targets
            .get(object.model)
            .cloned()
            .unwrap_or_else(|_| SdfPipeline::new(object.pipeline.clone()));
        // A new entity, so nothing of the old box's grid and room is left on it.
        self.commands.entity(object.model).despawn();
        object.model = self.spawn_model(loaded, pipeline);
        object.source = source;
        Ok(())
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
            (None, ObjectFile::new(SourceFile::obj(bytes)?, Vec::new()))
        };
        self.replace(old, object_path, file_name(path), file)
    }

    /// Starts an object with no mesh and no steps, in a work box `size` model units a side
    /// or the default's, in place of `old`.
    pub(super) fn start_blank(
        &mut self,
        size: Option<f32>,
        old: Option<&OpenObject>,
    ) -> Result<(), ObjectError> {
        let size = size.unwrap_or(WorkBox::default().side());
        let file = ObjectFile::new(SourceFile::Blank { size }, Vec::new());
        self.replace(old, None, BLANK_NAME.into(), file)
    }

    /// Puts the object in `file`, called `name` and saved at `path` if it is, in place of
    /// `old`.
    fn replace(
        &mut self,
        old: Option<&OpenObject>,
        path: Option<PathBuf>,
        name: String,
        file: ObjectFile,
    ) -> Result<(), ObjectError> {
        let source = file.source.load()?;
        if let Some(old) = old {
            self.commands.entity(old.model).despawn();
        }
        let pipeline = self
            .pipelines
            .add(file::pipeline_of(&file.steps, &mut self.sources));
        let model = self.spawn_model(source, SdfPipeline::new(pipeline.clone()));
        if let Some(editor) = self.editor.as_mut() {
            editor.object_replaced();
        }
        self.commands.insert_resource(OpenObject {
            path,
            name,
            saved_size: file.source.box_size(),
            source: file.source,
            pipeline,
            saved: file.steps,
            model,
        });
        Ok(())
    }

    /// Spawns the entity `pipeline` runs on, from `source`. Only its result, a child, is drawn
    /// there.
    fn spawn_model(&mut self, source: Source, pipeline: SdfPipeline) -> Entity {
        let common = (VoxelizeTargetMarker, pipeline, Visibility::Hidden);
        match source {
            Source::Mesh(mesh) => {
                let (min, max) = bounds(&mesh);
                let mesh = self.meshes.add(*mesh);
                let placement = place(min, max);
                let model = self
                    .commands
                    .spawn((common, BvhTargetMarker, Mesh3d(mesh.clone()), placement))
                    .id();
                #[cfg(feature = "distill-dev")]
                self.spawn_source_view(model, mesh, (max - min).max_element());
                model
            }
            Source::Blank(work_box) => {
                let bounds = work_box.bounds();
                self.commands
                    .spawn((
                        common,
                        FieldSource::Blank(work_box),
                        // As a mesh gets one of its own.
                        Aabb::from_min_max(bounds.min, bounds.max),
                        place(bounds.min, bounds.max),
                    ))
                    .id()
            }
        }
    }

    /// Draws `mesh`, `longest` along its longest side, beside `model`'s result.
    #[cfg(feature = "distill-dev")]
    fn spawn_source_view(&mut self, model: Entity, mesh: Handle<Mesh>, longest: f32) {
        self.commands.spawn((
            ChildOf(model),
            SourceView,
            Mesh3d(mesh),
            MeshMaterial3d(self.materials.add(StandardMaterial {
                base_color: Color::linear_rgba(1.0, 0.0, 0.0, 1.0),
                ..default()
            })),
            bevy::pbr::wireframe::Wireframe,
            Transform::from_translation(-Vec3::X * SOURCE_APART * longest),
            Visibility::Visible,
        ));
    }
}

/// What a blank object is called until it is saved.
const BLANK_NAME: &str = "untitled";

/// How large a model is shown, in world units along its longest side, whatever its own
/// units. Only its transform is scaled: its grid, its scripts and its exports keep the
/// mesh's units.
const SHOWN_SIZE: f32 = 2.0;

/// How far the source mesh is drawn from the result, along -X, in lengths of its longest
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

/// The corners of the box around `mesh`, both the origin for one with no vertices.
fn bounds(mesh: &Mesh) -> (Vec3, Vec3) {
    mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        .and_then(|positions| positions.as_float3())
        .into_iter()
        .flatten()
        .map(|&p| (Vec3::from(p), Vec3::from(p)))
        .reduce(|(min, max), (p, _)| (min.min(p), max.max(p)))
        .unwrap_or_default()
}

/// Scales what lies between `min` and `max` to [`SHOWN_SIZE`] and puts its middle on the
/// origin, where its result is drawn.
fn place(min: Vec3, max: Vec3) -> Transform {
    let longest = (max - min).max_element();
    let scale = if longest > 0.0 {
        SHOWN_SIZE / longest
    } else {
        1.0
    };
    let middle = (min + max) / 2.0 * scale;
    Transform::from_translation(-middle).with_scale(Vec3::splat(scale))
}

/// Whether `path` is named as an object file, rather than a mesh.
pub(crate) fn is_object_file(path: &Path) -> bool {
    path.to_string_lossy().ends_with(OBJECT_EXTENSION)
}

/// Why `command` failed at `path`, as the user is told it.
pub(super) fn failure(command: FileCommand, path: &Path, error: &ObjectError) -> String {
    let verb = match command {
        FileCommand::New => "start",
        FileCommand::Open => "open",
        FileCommand::ImportMesh => "import",
        _ => "save",
    };
    format!("Could not {verb} {}: {error}", path.display())
}

/// Why an object with no mesh could not be started, as the user is told it.
pub(super) fn not_started(error: &ObjectError) -> String {
    format!("Could not start an object: {error}")
}

/// Carries out the new, open, import and save commands.
pub fn run_file_command(
    In(command): In<Command>,
    mut object: Option<ResMut<OpenObject>>,
    mut models: Models,
) -> Result<Outcome, CommandError> {
    models.flush_editor(object.as_deref_mut());
    let discard_unsaved = match command {
        Command::New {
            discard_unsaved, ..
        }
        | Command::Open {
            discard_unsaved, ..
        }
        | Command::Import {
            discard_unsaved, ..
        } => discard_unsaved,
        Command::Save { path } => return save(object.as_deref_mut(), path, &models),
        _ => return Err(CommandError::new("Not a file command.")),
    };
    let object = object.as_deref();
    if !discard_unsaved
        && let Some(object) = object
        && models.unsaved(object)
    {
        return Err(CommandError::new(format!(
            "{} has unsaved changes: save it first, or discard them.",
            object.name
        )));
    }
    let mut load = |command: FileCommand, path: &Path| {
        models
            .load(command, path, object)
            .map_err(|error| failure(command, path, &error))
    };
    match command {
        Command::Open { path, .. } => load(FileCommand::Open, &path),
        Command::Import { path, .. } => load(FileCommand::ImportMesh, &path),
        Command::New { size, .. } => models
            .start_blank(size, object)
            .map_err(|error| not_started(&error)),
        _ => unreachable!("only file commands get here"),
    }
    .map_err(CommandError::new)?;
    Ok(Outcome::Done)
}

/// Sets the size of the open object's work box, `size` model units a side, keeping its steps
/// and its history. Only an object with no mesh has one.
pub fn set_box_size(
    In(size): In<f32>,
    object: Option<ResMut<OpenObject>>,
    mut models: Models,
) -> Result<Outcome, CommandError> {
    let mut object = object.ok_or_else(|| CommandError::new("No object is open."))?;
    if object.box_size().is_none() {
        return Err(CommandError::new(format!(
            "{} has a mesh, which sets its size: only an object without one has a work box.",
            object.name
        )));
    }
    models
        .resize(&mut object, size)
        .map_err(|error| CommandError::new(format!("Could not set the size: {error}")))?;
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

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    /// A size still being typed is part of what is saved, or asked about.
    #[test]
    fn a_work_box_size_still_being_typed_is_put_in() {
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Pipeline>>();
        world.init_resource::<Assets<ScriptSource>>();
        world.init_resource::<Editor>();
        world
            .run_system_once(|mut models: Models| models.start_blank(None, None).unwrap())
            .unwrap();
        let typed_on = world.resource::<OpenObject>().model;
        world.resource_mut::<Editor>().hold_box_size(typed_on, 5.0);

        world
            .run_system_once(|mut models: Models, mut object: ResMut<OpenObject>| {
                models.flush_editor(Some(&mut *object));
                assert!(models.unsaved(&object));
            })
            .unwrap();

        let object = world.resource::<OpenObject>();
        assert_eq!(object.box_size(), Some(5.0));
        assert_ne!(object.model, typed_on);
        assert!(world.get_entity(typed_on).is_err(), "the old one is gone");
        assert!(world.get::<SdfPipeline>(object.model).is_some());
    }
}
