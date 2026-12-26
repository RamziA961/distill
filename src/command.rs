//! Carrying out commands: everything that can be done to the open object, as data. A
//! [`Command`] (from `distill_protocol`, shared with the app's clients) says all it needs,
//! with no dialog or question left to ask, and [`run`] is the one place each is carried
//! out, answering with an [`Outcome`] or why it could not be done.
//!
//! The pipeline window and the keys send commands as [`RunCommand`] messages, run once a
//! frame; what goes wrong is shown as an error. Asking for a path or about unsaved changes
//! is theirs, done before the command is sent. The control server runs commands as it
//! receives them and answers with the outcome.

use bevy::{
    ecs::system::{RegisteredSystemError, SystemInput},
    prelude::*,
};
use distill_bevy::ScriptSource;
pub use distill_protocol::{Command, Outcome};

use crate::{
    editor::Editor,
    object::{self, Actor, Move},
    output::{self, ExportKind, ExportRequest, SlicesAs},
};

pub struct CommandPlugin;

impl Plugin for CommandPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<RunCommand>()
            .add_message::<CommandFailed>()
            .add_systems(Update, run_sent);
    }
}

/// A command to run in this frame, from the pipeline window or the keys.
#[derive(Message, Clone, Debug)]
pub struct RunCommand(pub Command);

/// Why a command was not carried out, in a sentence for the user.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct CommandError {
    message: String,
    /// Whether it can be, once the steps have run: the same command is to be sent again.
    not_ready: bool,
}

impl CommandError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            not_ready: false,
        }
    }

    pub fn not_ready(message: impl Into<String>) -> Self {
        Self {
            not_ready: true,
            ..Self::new(message)
        }
    }

    pub fn is_not_ready(&self) -> bool {
        self.not_ready
    }
}

/// A command sent as a message that could not be carried out, to be shown.
#[derive(Message, Clone, Debug)]
pub struct CommandFailed(pub CommandError);

/// Carries out `command`, sent from the app, and notes any change it made to the steps as
/// the user's.
pub fn run(world: &mut World, command: Command) -> Result<Outcome, CommandError> {
    run_by(world, command, Actor::You)
}

/// Carries out `command` for `by`, and notes any change it made to the steps as theirs.
/// A change already made, such as an edit that settled in the script editor this frame, is
/// noted first as the user's, so it is not taken for the command's.
pub fn run_by(world: &mut World, command: Command, by: Actor) -> Result<Outcome, CommandError> {
    // What is being typed goes in first, or it would be put over a script changed under it.
    if matches!(
        command,
        Command::SetValue { .. } | Command::SetScript { .. }
    ) {
        settle_typing(world);
    }
    note(world, Actor::You);
    let outcome = carry_out(world, command);
    note(world, by);
    outcome
}

fn settle_typing(world: &mut World) {
    if world.contains_resource::<Editor>() {
        world.resource_scope(|world, mut editor: Mut<Editor>| {
            if let Some(mut sources) = world.get_resource_mut::<Assets<ScriptSource>>() {
                editor.flush(&mut sources);
            }
        });
    }
}

fn note(world: &mut World, by: Actor) {
    if let Err(error) = world.run_system_cached_with(object::note_changes, by) {
        error!("The change could not be noted: {error}");
    }
}

fn carry_out(world: &mut World, command: Command) -> Result<Outcome, CommandError> {
    // Each kind of command is a system of its own, given what the command says.
    fn ran<I: SystemInput>(
        result: Result<
            Result<Outcome, CommandError>,
            RegisteredSystemError<I, Result<Outcome, CommandError>>,
        >,
    ) -> Result<Outcome, CommandError> {
        result.map_err(|error| CommandError::new(format!("The command could not run: {error}")))?
    }
    match command {
        Command::New { .. }
        | Command::Open { .. }
        | Command::Import { .. }
        | Command::Save { .. } => {
            ran(world.run_system_cached_with(object::run_file_command, command))
        }
        Command::SetBoxSize { size } => {
            ran(world.run_system_cached_with(object::set_box_size, size))
        }
        Command::ExportMesh { dir, name, format } => {
            let kind = ExportKind::Mesh(format.unwrap_or_default());
            output::export(world, ExportRequest { dir, name, kind })
        }
        Command::ExportSlices {
            dir,
            kind,
            name,
            unzipped,
        } => {
            let written_as = match unzipped {
                true => SlicesAs::Files,
                false => SlicesAs::OneFile(None),
            };
            let kind = ExportKind::Slices(kind.unwrap_or_default(), written_as);
            output::export(world, ExportRequest { dir, name, kind })
        }
        Command::AddStep { .. }
        | Command::RemoveStep { .. }
        | Command::MoveStep { .. }
        | Command::SetEnabled { .. }
        | Command::RenameStep { .. }
        | Command::SetScript { .. }
        | Command::SetValue { .. }
        | Command::Preview { .. } => ran(world.run_system_cached_with(object::edit_steps, command)),
        Command::Undo => ran(world.run_system_cached_with(object::move_history, Move::Undo)),
        Command::Redo => ran(world.run_system_cached_with(object::move_history, Move::Redo)),
    }
}

/// Runs the commands sent as messages this frame, in order.
pub(crate) fn run_sent(world: &mut World) {
    let sent: Vec<RunCommand> = world
        .resource_mut::<Messages<RunCommand>>()
        .drain()
        .collect();
    for RunCommand(command) in sent {
        if let Err(error) = run(world, command) {
            error!("{error}");
            world.write_message(CommandFailed(error));
        }
    }
}
