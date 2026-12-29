//! The open object in the app's window. This covers the file dialogs, the questions about
//! unsaved changes, the window's title, and closing the window.

use std::path::PathBuf;

use bevy::{
    ecs::system::SystemParam,
    prelude::*,
    window::{PrimaryWindow, WindowCloseRequested},
};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use distill_bevy::{Pipeline, ScriptSource};
use distill_core::object::OBJECT_EXTENSION;

use super::{dialog, export_panel::ExportPanel, theme::Button};
use crate::{
    command::{CommandFailed, run_sent},
    files::{self, Picked, Picking, is_written_since, starting_in},
    object::{
        Actor, DraftAnswered, FileCommand, Models, OpenObject, RestoreDraft, examples::Example,
        failure, is_object_file, not_started, save,
    },
};

/// What the window adds: opening a first object or mesh, the file dialogs, the questions about
/// unsaved changes, the window's title, and closing the window.
pub struct ObjectWindowPlugin {
    /// What to open first, from the command line.
    pub first: Option<First>,
}

/// What the window opens with.
#[derive(Clone, Debug)]
pub enum First {
    /// An object without a mesh, in a work box whose sides are `size` model units long.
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
            .add_message::<OpenExample>()
            .add_message::<RestoreDraft>()
            .add_message::<DraftAnswered>()
            .init_resource::<Prompts>()
            .insert_resource(OpenFirst(self.first.clone()))
            .add_systems(Startup, open_first)
            .add_systems(
                Update,
                (
                    ask_to_quit,
                    handle_requests,
                    open_example,
                    restore_draft,
                    finish_dialog,
                    act_on_answer,
                    answer_restore,
                    show_failures,
                    show_title,
                )
                    .chain()
                    // If the click that saves also ends an edit, the edit is part of what is
                    // saved.
                    .after(run_sent),
            )
            .add_systems(EguiPrimaryContextPass, draw_prompts);
    }
}

/// A [`FileCommand`] that was asked for in the window.
#[derive(Message, Clone, Copy, Debug)]
pub struct FileRequest(pub FileCommand);

/// An example that was picked in the window.
#[derive(Message, Clone, Copy, Debug)]
pub struct OpenExample(pub &'static Example);

/// What the window is waiting for the user to answer, and what went wrong.
#[derive(Resource, Default)]
struct Prompts {
    asking: Asking,
    error: Option<String>,
    /// A draft that was asked for, and how far it has got.
    restoring: Restoring,
}

#[derive(Default)]
enum Restoring {
    #[default]
    Nothing,
    /// Waiting until the user has nothing else to answer.
    Waiting(RestoreDraft),
    /// The user has been asked about it, if that was necessary.
    Asked,
    Opened,
}

/// Whether the window is waiting for the user, or will be once a draft is opened.
#[derive(SystemParam)]
pub struct Waiting<'w> {
    // Neither of these exists without a window.
    prompts: Option<Res<'w, Prompts>>,
    exporting: Option<Res<'w, ExportPanel>>,
}

impl Waiting<'_> {
    /// Whether a draft that is asked for now would have to wait for the user too.
    pub fn is_waiting(&self) -> bool {
        let asking = |prompts: &Res<Prompts>| !matches!(prompts.asking, Asking::Nothing);
        let picking = |exporting: &Res<ExportPanel>| exporting.is_picking();
        self.prompts.as_ref().is_some_and(asking) || self.exporting.as_ref().is_some_and(picking)
    }
}

/// What the user is being asked. This is only one thing at a time.
#[derive(Default)]
enum Asking {
    #[default]
    Nothing,
    /// Which file to open, for Open or ImportMesh.
    FileToOpen(FileCommand, Picking<Picked>),
    WhereToSave(Picking<PathBuf>),
    /// What to do with unsaved changes, which `next` would lose.
    Unsaved {
        next: Next,
        answer: Option<Answer>,
    },
}

/// Something that replaces or closes the open object. The user is asked about unsaved changes
/// only at this point, when everything else is known, so that the answer applies to the current
/// state of the object.
enum Next {
    Quit,
    New,
    /// Open the file that was picked, for Open or ImportMesh.
    Open(FileCommand, Picked),
    Example(&'static Example),
    /// Restore changes from earlier that were not saved.
    Restore(Box<RestoreDraft>),
}

#[derive(Clone, Copy)]
enum Answer {
    Save,
    Discard,
}

/// The open object in its window, and what is needed to replace, save and close it there.
#[derive(SystemParam)]
struct Desk<'w, 's> {
    prompts: ResMut<'w, Prompts>,
    object: Option<ResMut<'w, OpenObject>>,
    models: Models<'w, 's>,
    exit: MessageWriter<'w, AppExit>,
}

impl Desk<'_, '_> {
    /// Does `next`. If it would lose changes, asks about them first.
    fn go_on(&mut self, next: Next) {
        self.models.flush_edits(self.object.as_deref_mut());
        let object = self.object.as_deref();
        if object.is_some_and(|object| self.models.unsaved(object)) {
            self.prompts.asking = Asking::Unsaved { next, answer: None };
        } else {
            self.carry_out(next);
        }
    }

    /// Does `next`, whatever is lost.
    fn carry_out(&mut self, next: Next) {
        let object = self.object.as_deref();
        let done = match next {
            Next::Quit => {
                self.exit.write(AppExit::Success);
                Ok(())
            }
            Next::New => {
                (self.models.start_blank(None, object)).map_err(|error| not_started(&error))
            }
            Next::Example(example) => (self.models.open_example(example, object))
                .map_err(|error| format!("Could not open the example: {error}")),
            Next::Open(command, picked) => {
                let path = picked.path.clone();
                // Only read the file now, because the open object may just have been saved
                // there.
                (self.models.load(command, &path, picked.read(), object))
                    .map_err(|error| failure(command, &path, &error))
            }
            Next::Restore(restore) => {
                let RestoreDraft { mut draft, taken } = *restore;
                // Only check this now, because the draft's file may just have been saved. If the
                // draft were saved there later, it would overwrite newer work.
                draft.path = draft.path.filter(|path| !is_written_since(path, taken));
                // It is not known what the file contained when the draft's object was opened, so
                // an agent cannot replace it until the user has saved.
                self.models.replace(object, draft, None, false);
                self.prompts.restoring = Restoring::Opened;
                Ok(())
            }
        };
        if let Err(error) = done {
            self.prompts.error = Some(error);
        }
    }

    /// Saves the object at `path`, or where it was last saved. Returns whether this worked, and
    /// tells the user if it did not.
    fn save(&mut self, path: Option<PathBuf>) -> bool {
        self.models.flush_edits(self.object.as_deref_mut());
        let saved = save(
            self.object.as_deref_mut(),
            path,
            &self.models,
            Actor::You,
            false,
        );
        if let Err(error) = &saved {
            self.prompts.error = Some(error.to_string());
        }
        saved.is_ok()
    }
}

/// Opens what the command line asks for. If it asks for nothing, the app starts with nothing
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

/// Turns closing the app's window into a request to quit, so that unsaved changes are not lost.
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
    mut desk: Desk,
    exporting: Res<ExportPanel>,
) {
    for &FileRequest(command) in requests.read() {
        let waiting = match desk.prompts.asking {
            Asking::Nothing => exporting.is_picking(),
            // Closing the window asks about that instead.
            Asking::Unsaved { .. } => command != FileCommand::Quit,
            _ => true,
        };
        if waiting {
            continue;
        }
        match command {
            FileCommand::Save | FileCommand::SaveAs => {
                let Some(object) = desk.object.as_deref() else {
                    continue;
                };
                if command == FileCommand::SaveAs || object.path().is_none() {
                    let picking = pick_where_to_save(object);
                    desk.prompts.asking = Asking::WhereToSave(picking);
                } else {
                    desk.save(None);
                }
            }
            FileCommand::Open | FileCommand::ImportMesh => {
                let picking = pick_to_open(command, desk.object.as_deref());
                desk.prompts.asking = Asking::FileToOpen(command, picking);
            }
            FileCommand::New => desk.go_on(Next::New),
            FileCommand::Quit => desk.go_on(Next::Quit),
        }
    }
}

/// Opens an example that was picked, unless the window is waiting for the user to answer
/// something else.
fn open_example(mut picked: MessageReader<OpenExample>, mut desk: Desk) {
    if let Some(&OpenExample(example)) = picked.read().last()
        && matches!(desk.prompts.asking, Asking::Nothing)
    {
        desk.go_on(Next::Example(example));
    }
}

/// Opens a draft that was asked for, once the window is not waiting for the user to answer
/// anything else.
fn restore_draft(
    mut drafts: MessageReader<RestoreDraft>,
    mut desk: Desk,
    exporting: Res<ExportPanel>,
) {
    if let Some(asked) = drafts.read().last() {
        desk.prompts.restoring = Restoring::Waiting(asked.clone());
    }
    if !matches!(desk.prompts.restoring, Restoring::Waiting(_))
        || !matches!(desk.prompts.asking, Asking::Nothing)
        || exporting.is_picking()
    {
        return;
    }
    let restoring = std::mem::replace(&mut desk.prompts.restoring, Restoring::Asked);
    if let Restoring::Waiting(draft) = restoring {
        desk.go_on(Next::Restore(Box::new(draft)));
    }
}

/// Reports what happened to a draft that was asked for, no matter how the question about it was
/// closed.
fn answer_restore(mut prompts: ResMut<Prompts>, mut answers: MessageWriter<DraftAnswered>) {
    let is_open = match (&prompts.restoring, &prompts.asking) {
        (Restoring::Nothing | Restoring::Waiting(_), _) => return,
        (
            Restoring::Asked,
            Asking::Unsaved {
                next: Next::Restore(_),
                ..
            },
        ) => return,
        (Restoring::Asked, _) => false,
        (Restoring::Opened, _) => true,
    };
    prompts.restoring = Restoring::Nothing;
    answers.write(DraftAnswered { is_open });
}

/// A dialog of the system, which starts in the folder of the open object.
fn dialog_beside(object: Option<&OpenObject>) -> rfd::AsyncFileDialog {
    starting_in(object.and_then(|object| object.path()?.parent()))
}

/// Asks which file to open with `command`, which is Open or ImportMesh.
fn pick_to_open(command: FileCommand, object: Option<&OpenObject>) -> Picking<Picked> {
    let dialog = dialog_beside(object);
    files::pick_to_read(if command == FileCommand::Open {
        dialog.add_filter("distill object", &[OBJECT_EXTENSION])
    } else {
        // On some desktops, upper and lower case make a difference.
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

/// Does what the file dialog was opened for, once the user has answered it.
fn finish_dialog(mut desk: Desk) {
    match &mut desk.prompts.asking {
        Asking::FileToOpen(command, picking) => {
            let command = *command;
            let Some(answer) = picking.answer() else {
                return;
            };
            desk.prompts.asking = Asking::Nothing;
            if let Some(picked) = answer {
                desk.go_on(Next::Open(command, picked));
            }
        }
        Asking::WhereToSave(picking) => {
            let Some(answer) = picking.answer() else {
                return;
            };
            desk.prompts.asking = Asking::Nothing;
            if let Some(path) = answer {
                desk.save(Some(path));
            }
        }
        Asking::Nothing | Asking::Unsaved { .. } => {}
    }
}

/// Saves the unsaved changes or not, as the user answered, and then does what was waiting for
/// that. If the changes cannot be saved, it is not done, because they would be lost.
fn act_on_answer(mut desk: Desk) {
    let Asking::Unsaved {
        answer: Some(answer),
        ..
    } = desk.prompts.asking
    else {
        return;
    };
    let Asking::Unsaved { next, .. } = std::mem::take(&mut desk.prompts.asking) else {
        return;
    };
    let go_on = match answer {
        Answer::Save => desk.save(None),
        Answer::Discard => true,
    };
    if go_on {
        desk.carry_out(next);
    }
}

/// Shows why a command from the editor or the keys could not be carried out.
fn show_failures(mut failures: MessageReader<CommandFailed>, mut prompts: ResMut<Prompts>) {
    if let Some(CommandFailed(error)) = failures.read().last() {
        prompts.error = Some(error.to_string());
    }
}

/// The title is "cow.obj * — distill". The star is shown while there are unsaved changes.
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
            format!("{}{star} — distill", object.name())
        }
        None => "distill".to_string(),
    };
    files::show_in_tab(&title, unsaved);
    if window.title != title {
        window.title = title;
    }
}

/// Asks what to do with unsaved changes, and shows errors from opening or saving.
fn draw_prompts(
    mut contexts: EguiContexts,
    mut prompts: ResMut<Prompts>,
    object: Option<Res<OpenObject>>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    if let Asking::Unsaved { answer, .. } = &mut prompts.asking {
        let name = object.as_ref().map_or("The object", |object| object.name());
        // The user could still cancel a download, and the object would then be gone.
        let can_save = files::ON_DISK
            && object
                .as_ref()
                .is_some_and(|object| object.path().is_some());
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
            dialog::show(&ctx, "unsaved changes", &title, body, |ui, _| {
                (
                    can_save && ui.add(Button::primary("Save")).clicked(),
                    ui.add(Button::danger("Discard")).clicked(),
                    ui.add(Button::secondary("Cancel")).clicked(),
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
