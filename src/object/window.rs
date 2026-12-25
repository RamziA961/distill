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
    FileCommand, OpenObject,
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
                    act_on_answer,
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
pub struct FileRequest(pub FileCommand);

/// What the window waits on the user for, and what went wrong.
#[derive(Resource, Default)]
struct Prompts {
    asking: Asking,
    error: Option<String>,
}

/// One thing at a time.
#[derive(Default)]
enum Asking {
    #[default]
    Nothing,
    /// The file to open, with Open or ImportMesh.
    FileToOpen(FileCommand, Picking<Opened>),
    WhereToSave(Picking<PathBuf>),
    /// What to do with unsaved changes, which `next` would lose.
    Unsaved {
        next: Next,
        answer: Option<Answer>,
    },
}

/// What replaces or closes the open object. Unsaved changes are asked about only here, when
/// all else is known, so the answer is about the object as it is.
enum Next {
    Quit,
    New,
    /// The file picked, with Open or ImportMesh.
    Open(FileCommand, Opened),
}

#[derive(Clone, Copy)]
enum Answer {
    Save,
    Discard,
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
        requests.write(FileRequest(FileCommand::Quit));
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
    for &FileRequest(command) in requests.read() {
        let waiting = match prompts.asking {
            Asking::Nothing => exporting.is_picking(),
            // Closing the window asks about that instead.
            Asking::Unsaved { .. } => command != FileCommand::Quit,
            _ => true,
        };
        if waiting {
            continue;
        }
        let next = match command {
            FileCommand::Save | FileCommand::SaveAs => {
                let Some(object) = object.as_deref_mut() else {
                    continue;
                };
                models.flush_editor(Some(object));
                if command == FileCommand::SaveAs || object.path.is_none() {
                    prompts.asking = Asking::WhereToSave(pick_where_to_save(object));
                } else if let Err(error) = save(Some(object), None, &models) {
                    prompts.error = Some(error.to_string());
                }
                continue;
            }
            FileCommand::Open | FileCommand::ImportMesh => {
                prompts.asking =
                    Asking::FileToOpen(command, pick_to_open(command, object.as_deref()));
                continue;
            }
            FileCommand::New => Next::New,
            FileCommand::Quit => Next::Quit,
        };
        go_on(
            next,
            &mut prompts,
            object.as_deref_mut(),
            &mut models,
            &mut exit,
        );
    }
}

/// Does `next`, or first asks about the changes it would lose.
fn go_on(
    next: Next,
    prompts: &mut Prompts,
    mut object: Option<&mut OpenObject>,
    models: &mut Models,
    exit: &mut MessageWriter<AppExit>,
) {
    models.flush_editor(object.as_deref_mut());
    if object
        .as_deref()
        .is_some_and(|object| models.unsaved(object))
    {
        prompts.asking = Asking::Unsaved { next, answer: None };
    } else {
        carry_out(next, prompts, object.as_deref(), models, exit);
    }
}

/// Does `next`, whatever is lost.
fn carry_out(
    next: Next,
    prompts: &mut Prompts,
    object: Option<&OpenObject>,
    models: &mut Models,
    exit: &mut MessageWriter<AppExit>,
) {
    prompts.asking = Asking::Nothing;
    let done = match next {
        Next::Quit => {
            exit.write(AppExit::Success);
            Ok(())
        }
        Next::New => models
            .start_blank(None, object)
            .map_err(|error| not_started(&error)),
        Next::Open(command, Opened { path, contents }) => models
            .load(command, &path, contents, object)
            .map_err(|error| failure(command, &path, &error)),
    };
    if let Err(error) = done {
        prompts.error = Some(error);
    }
}

/// The system's dialogs, which start in the open object's folder.
fn dialog_beside(object: Option<&OpenObject>) -> rfd::AsyncFileDialog {
    starting_in(object.and_then(|object| object.path.as_deref()?.parent()))
}

/// Asks for the file to open with `command`: Open or ImportMesh.
fn pick_to_open(command: FileCommand, object: Option<&OpenObject>) -> Picking<Opened> {
    let dialog = dialog_beside(object);
    files::pick_to_read(if command == FileCommand::Open {
        dialog.add_filter("distill object", &[OBJECT_EXTENSION])
    } else {
        // Some desktops tell the cases apart.
        dialog.add_filter(
            "Mesh",
            &["obj", "stl", "glb", "gltf", "OBJ", "STL", "GLB", "GLTF"],
        )
    })
}

fn pick_where_to_save(object: &OpenObject) -> Picking<PathBuf> {
    let dialog = dialog_beside(Some(object)).add_filter("distill object", &[OBJECT_EXTENSION]);
    let name = format!("{}.{OBJECT_EXTENSION}", object.export_name());
    files::pick_to_write(dialog, name)
}

/// Does what the file dialog was opened for, once it is answered.
fn finish_dialog(
    mut prompts: ResMut<Prompts>,
    mut object: Option<ResMut<OpenObject>>,
    mut models: Models,
    mut exit: MessageWriter<AppExit>,
) {
    match &mut prompts.asking {
        Asking::FileToOpen(command, picking) => {
            let command = *command;
            let Some(answer) = picking.answer() else {
                return;
            };
            prompts.asking = Asking::Nothing;
            if let Some(opened) = answer {
                go_on(
                    Next::Open(command, opened),
                    &mut prompts,
                    object.as_deref_mut(),
                    &mut models,
                    &mut exit,
                );
            }
        }
        Asking::WhereToSave(picking) => {
            let Some(answer) = picking.answer() else {
                return;
            };
            prompts.asking = Asking::Nothing;
            if let Some(path) = answer
                && let Err(error) = save(object.as_deref_mut(), Some(path), &models)
            {
                prompts.error = Some(error.to_string());
            }
        }
        Asking::Nothing | Asking::Unsaved { .. } => {}
    }
}

/// Saves the unsaved changes asked about, or not, then does what waited on that. If they
/// cannot be saved it is not done, as they would be lost.
fn act_on_answer(
    mut prompts: ResMut<Prompts>,
    mut object: Option<ResMut<OpenObject>>,
    mut models: Models,
    mut exit: MessageWriter<AppExit>,
) {
    let Asking::Unsaved {
        answer: Some(answer),
        ..
    } = prompts.asking
    else {
        return;
    };
    let Asking::Unsaved { mut next, .. } = std::mem::take(&mut prompts.asking) else {
        return;
    };
    let mut object = object.as_deref_mut();
    models.flush_editor(object.as_deref_mut());
    if matches!(answer, Answer::Save) {
        if let Err(error) = save(object.as_deref_mut(), None, &models) {
            prompts.error = Some(error.to_string());
            return;
        }
        // It may be the file just saved.
        if let Next::Open(_, Opened { path, contents }) = &mut next {
            *contents = std::fs::read(path);
        }
    }
    carry_out(
        next,
        &mut prompts,
        object.as_deref(),
        &mut models,
        &mut exit,
    );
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
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    if let Asking::Unsaved { answer, .. } = &mut prompts.asking {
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
        let ((save, discard, cancel), left) =
            dialog::show(&ctx, "unsaved changes", &title, body, |ui| {
                (
                    can_save && dialog::main_button(ui, "Save"),
                    dialog::losing_button(ui, "Discard"),
                    dialog::button(ui, "Cancel"),
                )
            });
        if save {
            *answer = Some(Answer::Save);
        } else if discard {
            *answer = Some(Answer::Discard);
        } else if cancel || left {
            prompts.asking = Asking::Nothing;
        }
    }
    if let Some(error) = &prompts.error
        && dialog::show_error(&ctx, error)
    {
        prompts.error = None;
    }
    Ok(())
}
