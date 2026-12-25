//! The open object in the app's window: the file dialogs, the questions about unsaved
//! changes, the window's title and closing it.

use std::path::PathBuf;

use bevy::{
    prelude::*,
    window::{PrimaryWindow, WindowCloseRequested},
};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use distill_bevy::{Pipeline, ScriptSource};
use distill_core::object::OBJECT_EXTENSION;

use super::{
    Draft, FileCommand, OpenObject,
    files::{Models, failure, is_object_file, not_started, save},
};
use crate::{
    command::{CommandFailed, run_sent},
    dialog,
    files::{self, Opened, Picking, starting_in},
    output::ExportPanel,
};

/// What the window adds: the object or mesh to open first, the file dialogs, questions
/// about unsaved changes, the window's title and closing it.
pub struct ObjectWindowPlugin {
    /// What to open first, from the command line.
    pub first: Option<First>,
}

/// What the window opens on.
#[derive(Clone, Debug)]
pub enum First {
    /// An object with no mesh, in a work box `size` model units a side.
    Blank { size: f32 },
    /// The object or mesh in a file.
    File(PathBuf),
}

/// What to open first.
#[derive(Resource)]
struct OpenFirst(Option<First>);

impl Plugin for ObjectWindowPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<FileRequest>()
            .init_resource::<Prompts>()
            .insert_resource(OpenFirst(self.first.clone()))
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
                    .chain()
                    // An edit ended by the click that saves is part of what is saved.
                    .after(run_sent),
            )
            .add_systems(EguiPrimaryContextPass, draw_prompts);
    }
}

/// A [`FileCommand`] asked for in the window.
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

/// A file dialog that is open, and the dialog that is waiting for an answer.
#[derive(Resource, Default)]
struct Prompts {
    dialog: Option<Dialog>,
    /// What waits on unsaved changes being saved or discarded.
    confirm: Option<FileCommand>,
    /// The file already picked for it, if it is to open one.
    picked: Option<Opened>,
    error: Option<String>,
}

enum Dialog {
    /// For Open or ImportMesh.
    Load {
        command: FileCommand,
        picking: Picking<Opened>,
        /// The unsaved changes that were to be discarded as it opened, if any.
        discarding: Option<Box<Draft>>,
    },
    SaveAs(Picking<PathBuf>),
}

/// Opens what the command line asks for. With nothing asked, the app starts with nothing
/// open.
fn open_first(first: Res<OpenFirst>, mut models: Models, mut prompts: ResMut<Prompts>) {
    let path = match &first.0 {
        Some(First::File(path)) => path,
        Some(First::Blank { size }) => {
            if let Err(error) = models.start_blank(Some(*size), None) {
                prompts.error = Some(not_started(&error));
            }
            return;
        }
        None => return,
    };
    let command = if is_object_file(path) {
        FileCommand::Open
    } else {
        FileCommand::ImportMesh
    };
    if let Err(error) = models.load(command, path, std::fs::read(path), None) {
        prompts.error = Some(failure(command, path, &error));
    }
}

/// Closing the app's window asks to quit, so unsaved changes are not lost.
fn ask_to_quit(
    mut closing: MessageReader<WindowCloseRequested>,
    window: Single<Entity, With<PrimaryWindow>>,
    mut requests: MessageWriter<FileRequest>,
) {
    if closing.read().any(|close| close.window == *window) {
        requests.write(FileRequest::new(FileCommand::Quit));
    }
}

fn handle_requests(
    mut requests: MessageReader<FileRequest>,
    mut prompts: ResMut<Prompts>,
    mut object: Option<ResMut<OpenObject>>,
    mut models: Models,
    mut exit: MessageWriter<AppExit>,
    exporting: Res<ExportPanel>,
) {
    for request in requests.read() {
        // One of the system's dialogs at a time.
        if prompts.dialog.is_some() || exporting.is_picking() {
            continue;
        }
        let command = request.command;
        let mut object = object.as_deref_mut();
        models.flush_editor(object.as_deref_mut());
        match command {
            FileCommand::Save | FileCommand::SaveAs => {
                let Some(object) = object else {
                    continue;
                };
                if command == FileCommand::Save && object.path.is_some() {
                    if let Err(error) = save(Some(object), None, &models) {
                        prompts.error = Some(error.to_string());
                        // Whatever was to follow the save would lose what it did not save.
                        requests.clear();
                        prompts.picked = None;
                        return;
                    }
                } else {
                    prompts.dialog = Some(open_dialog(FileCommand::SaveAs, Some(object)));
                }
            }
            FileCommand::New | FileCommand::Open | FileCommand::ImportMesh | FileCommand::Quit => {
                let unsaved = object
                    .as_deref()
                    .is_some_and(|object| models.unsaved(object));
                if unsaved && !request.discard_unsaved {
                    prompts.confirm = Some(command);
                    prompts.picked = None;
                } else if command == FileCommand::Quit {
                    exit.write(AppExit::Success);
                } else if command == FileCommand::New {
                    if let Err(error) = models.start_blank(None, object.as_deref()) {
                        prompts.error = Some(not_started(&error));
                    }
                } else if let Some(opened) = prompts.picked.take() {
                    if let Err(error) = open(&mut models, command, opened, object.as_deref()) {
                        prompts.error = Some(error);
                    }
                } else {
                    let object = object.as_deref();
                    let mut dialog = open_dialog(command, object);
                    if let (Dialog::Load { discarding, .. }, Some(object)) = (&mut dialog, object) {
                        let draft = models.unsaved_draft(object).ok().flatten();
                        *discarding = draft.map(Box::new);
                    }
                    prompts.dialog = Some(dialog);
                }
            }
        }
    }
}

/// Opens the native file dialog for `command` (Open, ImportMesh or SaveAs), in the open
/// object's folder.
fn open_dialog(command: FileCommand, object: Option<&OpenObject>) -> Dialog {
    let folder = object.and_then(|object| object.path.as_deref()?.parent());
    let dialog = starting_in(folder);
    let objects =
        |dialog: rfd::AsyncFileDialog| dialog.add_filter("distill object", &[OBJECT_EXTENSION]);
    let load = |picking| Dialog::Load {
        command,
        picking,
        discarding: None,
    };
    match command {
        FileCommand::Open => load(files::pick_to_read(objects(dialog))),
        FileCommand::ImportMesh => {
            let dialog = dialog
                // Some desktops tell the cases apart.
                .add_filter(
                    "Mesh",
                    &["obj", "stl", "glb", "gltf", "OBJ", "STL", "GLB", "GLTF"],
                );
            load(files::pick_to_read(dialog))
        }
        _ => {
            let stem = object.map_or("untitled", OpenObject::export_name);
            let name = format!("{stem}.{OBJECT_EXTENSION}");
            Dialog::SaveAs(files::pick_to_write(objects(dialog), name))
        }
    }
}

/// Opens the file picked for `command` in place of `object`, or says why it could not.
fn open(
    models: &mut Models,
    command: FileCommand,
    Opened { path, contents }: Opened,
    object: Option<&OpenObject>,
) -> Result<(), String> {
    models
        .load(command, &path, contents, object)
        .map_err(|error| failure(command, &path, &error))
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
    let result = match dialog {
        Dialog::Load {
            command,
            picking,
            discarding,
        } => {
            let Some(answer) = picking.answer() else {
                return;
            };
            let (command, discarding) = (*command, discarding.take());
            models.flush_editor(object.as_deref_mut());
            let object = object.as_deref();
            // The app goes on beside the dialog, so there may be changes nobody was asked about.
            let unasked = match object.map(|object| models.unsaved_draft(object)) {
                None | Some(Ok(None)) => false,
                Some(Ok(Some(draft))) => {
                    !discarding.is_some_and(|discarding| draft.is(&discarding))
                }
                Some(Err(_)) => true,
            };
            match answer {
                Some(opened) if unasked => {
                    prompts.confirm = Some(command);
                    prompts.picked = Some(opened);
                    Ok(())
                }
                Some(opened) => open(&mut models, command, opened, object),
                None => Ok(()),
            }
        }
        Dialog::SaveAs(picking) => {
            let Some(answer) = picking.answer() else {
                return;
            };
            answer.map_or(Ok(()), |path| {
                save(object.as_deref_mut(), Some(path), &models)
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            })
        }
    };
    prompts.dialog = None;
    if let Err(error) = result {
        prompts.error = Some(error);
    }
}

/// Shows why a command sent from the editor or the keys could not be carried out.
fn show_failures(mut failures: MessageReader<CommandFailed>, mut prompts: ResMut<Prompts>) {
    if let Some(CommandFailed(error)) = failures.read().last() {
        prompts.error = Some(error.to_string());
    }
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
    let unsaved = (object.as_ref()).is_some_and(|object| object.unsaved(&pipelines, &sources));
    let title = match object {
        Some(object) => {
            let star = if unsaved { " *" } else { "" };
            format!("{}{star} — distill", object.name)
        }
        None => "distill".to_string(),
    };
    files::show_in_tab(&title, unsaved);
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
        // A download may yet be cancelled, and the object would be gone.
        let can_save =
            files::ON_DISK && object.as_ref().is_some_and(|object| object.path.is_some());
        let (title, body) = if can_save {
            (
                format!("Save changes to {name}?"),
                "They are lost otherwise.",
            )
        } else {
            (
                format!("Discard changes to {name}?"),
                "They have not been saved. To keep them, cancel and save first.",
            )
        };
        let go_on = FileRequest {
            command,
            discard_unsaved: true,
        };
        let ((go, cancel), left) = dialog::show(&ctx, "unsaved changes", &title, body, |ui| {
            let save = can_save && dialog::main_button(ui, "Save");
            let discard = dialog::losing_button(ui, "Discard");
            if save {
                requests.write(FileRequest::new(FileCommand::Save));
            }
            if save || discard {
                requests.write(go_on);
            }
            (save || discard, dialog::button(ui, "Cancel"))
        });
        if go || cancel || left {
            prompts.confirm = None;
        }
        if !go && (cancel || left) {
            prompts.picked = None;
        }
    }
    if let Some(error) = &prompts.error
        && dialog::show_error(&ctx, error)
    {
        prompts.error = None;
    }
    Ok(())
}
