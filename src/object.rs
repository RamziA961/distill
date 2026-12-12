//! The open object: a model and its pipeline, opened from an object file or imported from a
//! mesh, and saved as an object file. One object is open at a time. Its scripts and pipeline
//! live only in memory until the object is saved; there are no script or pipeline files to
//! save on their own.

use std::path::{Path, PathBuf};

use bevy::{
    ecs::system::SystemParam,
    prelude::*,
    tasks::{IoTaskPool, Task, block_on, futures_lite::FutureExt, poll_once},
    window::{PrimaryWindow, WindowCloseRequested},
};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use distill_bevy::{BvhTargetMarker, Pipeline, ScriptSource, SdfPipeline, VoxelizeTargetMarker};

use crate::{
    command::{Command, CommandError, CommandFailed, Outcome},
    editor::Editor,
};
use file::{MeshFile, OBJECT_EXTENSION, ObjectError, ObjectFile, StepFile};
pub use history::{Actor, History, Move, move_history, note_changes};
pub use steps::edit_steps;

mod file;
mod history;
mod steps;

/// The open object and its history, with or without a window.
pub struct ObjectPlugin;

impl Plugin for ObjectPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<History>()
            .add_systems(PostUpdate, history::note_other_changes);
    }
}

/// What the window adds: the object or mesh to open first, the file dialogs, questions
/// about unsaved changes, the window's title and closing it.
pub struct ObjectWindowPlugin {
    /// The object or mesh to open first, from the command line.
    pub open: Option<PathBuf>,
}

/// The object or mesh to open first.
#[derive(Resource)]
struct OpenFirst(Option<PathBuf>);

impl Plugin for ObjectWindowPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<FileRequest>()
            .init_resource::<Prompts>()
            .insert_resource(OpenFirst(self.open.clone()))
            .add_systems(Startup, open_first)
            .add_systems(
                Update,
                (
                    ask_to_quit,
                    handle_requests,
                    finish_dialog,
                    show_failures,
                    show_title,
                )
                    .chain(),
            )
            .add_systems(EguiPrimaryContextPass, draw_prompts);
    }
}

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

#[derive(Message, Clone, Copy, Debug)]
pub struct FileRequest {
    command: FileCommand,
    /// Go ahead even though the object has unsaved changes, which would otherwise be
    /// asked about first.
    discard_unsaved: bool,
}

impl FileRequest {
    pub fn new(command: FileCommand) -> Self {
        Self {
            command,
            discard_unsaved: false,
        }
    }
}

/// The object being edited.
#[derive(Resource)]
pub struct OpenObject {
    /// Where the object is saved; `None` until it is.
    path: Option<PathBuf>,
    /// What the window's title calls it: its file name.
    name: String,
    mesh: MeshFile,
    pipeline: Handle<Pipeline>,
    /// The steps as last opened or saved, to tell whether there is anything to save.
    saved: Vec<StepFile>,
    model: Entity,
}

impl OpenObject {
    fn steps(
        &self,
        pipelines: &Assets<Pipeline>,
        sources: &Assets<ScriptSource>,
    ) -> Result<Vec<StepFile>, ObjectError> {
        match pipelines.get(&self.pipeline) {
            Some(pipeline) => file::steps_of(pipeline, sources),
            None => Ok(Vec::new()),
        }
    }

    /// What the window's title calls the object: its file name.
    #[cfg(feature = "remote")]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Where the object is saved; `None` until it is.
    #[cfg(feature = "remote")]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// What exports are named by default: the object's file name without its extension,
    /// `cow` for `cow.distill.ron` or `cow.obj`.
    pub fn export_name(&self) -> &str {
        stem(&self.name)
    }

    pub fn unsaved(&self, pipelines: &Assets<Pipeline>, sources: &Assets<ScriptSource>) -> bool {
        self.steps(pipelines, sources)
            .map_or(true, |steps| steps != self.saved)
    }

    fn save(
        &mut self,
        path: PathBuf,
        pipelines: &Assets<Pipeline>,
        sources: &Assets<ScriptSource>,
    ) -> Result<(), ObjectError> {
        let steps = self.steps(pipelines, sources)?;
        let text = ObjectFile::new(self.mesh.clone(), steps.clone()).write();
        // Written beside and then moved over the old file, so a failed write leaves it whole.
        let partial = path.with_extension("ron.partial");
        std::fs::write(&partial, text)?;
        std::fs::rename(&partial, &path)?;
        self.name = file_name(&path);
        self.path = Some(path);
        self.saved = steps;
        Ok(())
    }
}

/// `name` without its extension: `cow` for `cow.distill.ron` or `cow.obj`.
fn stem(name: &str) -> &str {
    name.strip_suffix(&format!(".{OBJECT_EXTENSION}"))
        .or_else(|| name.rsplit_once('.').map(|(stem, _)| stem))
        .filter(|stem| !stem.is_empty())
        .unwrap_or(name)
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into(),
    )
}

/// A file dialog that is open, and the dialog that is waiting for an answer.
#[derive(Resource, Default)]
struct Prompts {
    dialog: Option<Dialog>,
    /// What waits on unsaved changes being saved or discarded.
    confirm: Option<FileCommand>,
    error: Option<String>,
}

struct Dialog {
    /// Open, ImportMesh or SaveAs.
    command: FileCommand,
    task: Task<Option<PathBuf>>,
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
    /// Puts in edits still settling in the editor, as they are part of what is saved, or
    /// lost.
    fn flush_editor(&mut self) {
        if let Some(editor) = self.editor.as_mut() {
            editor.flush(&mut self.sources);
        }
    }

    /// Opens the object file or imports the mesh at `path`, in place of `old`.
    fn load(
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

/// Opens the file named on the command line, an object or a mesh. Without one the app
/// starts with nothing open.
fn open_first(first: Res<OpenFirst>, mut models: Models, mut prompts: ResMut<Prompts>) {
    let Some(path) = first.0.clone() else {
        return;
    };
    let command = if is_object_file(&path) {
        FileCommand::Open
    } else {
        FileCommand::ImportMesh
    };
    if let Err(error) = models.load(command, &path, None) {
        prompts.error = Some(failure(command, &path, &error));
    }
}

pub(crate) fn is_object_file(path: &Path) -> bool {
    path.to_string_lossy().ends_with(OBJECT_EXTENSION)
}

fn failure(command: FileCommand, path: &Path, error: &ObjectError) -> String {
    let verb = match command {
        FileCommand::Open => "open",
        FileCommand::ImportMesh => "import",
        _ => "save",
    };
    format!("Could not {verb} {}: {error}", path.display())
}

/// Closing the window asks to quit, so unsaved changes are not lost.
fn ask_to_quit(
    mut closing: MessageReader<WindowCloseRequested>,
    mut requests: MessageWriter<FileRequest>,
) {
    if closing.read().count() > 0 {
        requests.write(FileRequest::new(FileCommand::Quit));
    }
}

fn handle_requests(
    mut requests: MessageReader<FileRequest>,
    mut prompts: ResMut<Prompts>,
    mut object: Option<ResMut<OpenObject>>,
    mut models: Models,
    mut exit: MessageWriter<AppExit>,
) {
    for request in requests.read() {
        if prompts.dialog.is_some() {
            continue;
        }
        models.flush_editor();
        let command = request.command;
        let object = object.as_deref_mut();
        match command {
            FileCommand::Save | FileCommand::SaveAs => {
                let Some(object) = object else {
                    continue;
                };
                if command == FileCommand::Save && object.path.is_some() {
                    if let Err(error) = save(Some(object), None, &models) {
                        prompts.error = Some(error.to_string());
                        // Whatever was to follow the save waits.
                        return;
                    }
                } else {
                    prompts.dialog = Some(open_dialog(FileCommand::SaveAs, Some(object)));
                }
            }
            FileCommand::Open | FileCommand::ImportMesh | FileCommand::Quit => {
                let unsaved = object
                    .as_deref()
                    .is_some_and(|object| object.unsaved(&models.pipelines, &models.sources));
                if unsaved && !request.discard_unsaved {
                    prompts.confirm = Some(command);
                } else if command == FileCommand::Quit {
                    exit.write(AppExit::Success);
                } else {
                    prompts.dialog = Some(open_dialog(command, object.as_deref()));
                }
            }
        }
    }
}

/// Opens the native file dialog for `command` (Open, ImportMesh or SaveAs), in the open
/// object's folder.
fn open_dialog(command: FileCommand, object: Option<&OpenObject>) -> Dialog {
    let mut dialog = rfd::AsyncFileDialog::new();
    if let Some(folder) = object
        .and_then(|object| object.path.as_deref())
        .and_then(Path::parent)
    {
        dialog = dialog.set_directory(folder);
    }
    let objects = |dialog: rfd::AsyncFileDialog| dialog.add_filter("distill object", &["ron"]);
    let picked = match command {
        FileCommand::Open => objects(dialog).pick_file().boxed(),
        FileCommand::ImportMesh => dialog.add_filter("OBJ mesh", &["obj"]).pick_file().boxed(),
        _ => {
            let stem = object.map_or("untitled", |object| {
                object
                    .name
                    .strip_suffix(&format!(".{OBJECT_EXTENSION}"))
                    .or_else(|| Path::new(&object.name).file_stem().and_then(|s| s.to_str()))
                    .unwrap_or(&object.name)
            });
            objects(dialog)
                .set_file_name(format!("{stem}.{OBJECT_EXTENSION}"))
                .save_file()
                .boxed()
        }
    };
    let task = IoTaskPool::get()
        .spawn(async move { picked.await.map(|handle| handle.path().to_path_buf()) });
    Dialog { command, task }
}

/// Does what the file dialog was opened for, once it is answered.
fn finish_dialog(
    mut prompts: ResMut<Prompts>,
    mut object: Option<ResMut<OpenObject>>,
    mut models: Models,
) {
    let Some(dialog) = prompts.dialog.as_mut() else {
        return;
    };
    let Some(answer) = block_on(poll_once(&mut dialog.task)) else {
        return;
    };
    let command = dialog.command;
    prompts.dialog = None;
    let Some(path) = answer else {
        return;
    };
    let result = if command == FileCommand::SaveAs {
        save(object.as_deref_mut(), Some(path), &models).map(|_| ())
    } else {
        models
            .load(command, &path, object.as_deref())
            .map_err(|error| CommandError::new(failure(command, &path, &error)))
    };
    if let Err(error) = result {
        prompts.error = Some(error.to_string());
    }
}

/// Shows why a command sent from the editor or the keys could not be carried out.
fn show_failures(mut failures: MessageReader<CommandFailed>, mut prompts: ResMut<Prompts>) {
    if let Some(CommandFailed(error)) = failures.read().last() {
        prompts.error = Some(error.to_string());
    }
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
        && object.unsaved(&models.pipelines, &models.sources)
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
fn save(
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

/// "cow.obj * — distill", the star while there are unsaved changes.
fn show_title(
    object: Option<Res<OpenObject>>,
    mut pipeline_events: MessageReader<AssetEvent<Pipeline>>,
    mut script_events: MessageReader<AssetEvent<ScriptSource>>,
    pipelines: Res<Assets<Pipeline>>,
    sources: Res<Assets<ScriptSource>>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
) {
    let edited = pipeline_events.read().count() + script_events.read().count() > 0;
    let replaced = object.as_ref().is_some_and(|object| object.is_changed());
    if !edited && !replaced {
        return;
    }
    let title = match object {
        Some(object) => {
            let star = if object.unsaved(&pipelines, &sources) {
                " *"
            } else {
                ""
            };
            format!("{}{star} — distill", object.name)
        }
        None => "distill".to_string(),
    };
    if window.title != title {
        window.title = title;
    }
}

/// Asks what to do with unsaved changes, and shows what went wrong opening or saving.
fn draw_prompts(
    mut contexts: EguiContexts,
    mut prompts: ResMut<Prompts>,
    object: Option<Res<OpenObject>>,
    mut requests: MessageWriter<FileRequest>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    if let Some(command) = prompts.confirm {
        let name = object.as_ref().map_or("The object", |object| &object.name);
        let can_save = object.as_ref().is_some_and(|object| object.path.is_some());
        let mut answered = false;
        egui::Modal::new(egui::Id::new("unsaved changes")).show(&ctx, |ui| {
            ui.label(format!("{name} has unsaved changes."));
            ui.horizontal(|ui| {
                if can_save && ui.button("Save").clicked() {
                    requests.write(FileRequest::new(FileCommand::Save));
                    requests.write(FileRequest {
                        command,
                        discard_unsaved: true,
                    });
                    answered = true;
                }
                if ui.button("Discard changes").clicked() {
                    requests.write(FileRequest {
                        command,
                        discard_unsaved: true,
                    });
                    answered = true;
                }
                answered |= ui.button("Cancel").clicked();
            });
        });
        if answered {
            prompts.confirm = None;
        }
    }
    if let Some(error) = prompts.error.clone() {
        let mut closed = false;
        egui::Modal::new(egui::Id::new("file error")).show(&ctx, |ui| {
            ui.colored_label(ui.visuals().error_fg_color, error);
            closed = ui.button("OK").clicked();
        });
        if closed {
            prompts.error = None;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_are_named_after_the_file_without_its_extension() {
        assert_eq!(stem("cow.distill.ron"), "cow");
        assert_eq!(stem("cow.obj"), "cow");
        assert_eq!(stem("my.cow.obj"), "my.cow");
        assert_eq!(stem("cow"), "cow");
        assert_eq!(stem(".obj"), ".obj");
    }
}
