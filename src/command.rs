//! Carries out commands. They cover everything that can be done to the open object, as data. A
//! [`Command`] comes from `distill_protocol`, which the app shares with its clients. It contains
//! everything that is needed, so no dialog or question is left to ask. [`run`] is the only place
//! where commands are carried out. It returns an [`Outcome`], or why the command could not be
//! carried out.
//!
//! The pipeline window and the keys send commands as [`RunCommand`] messages, which run once per
//! frame. If something goes wrong, it is shown as an error. If a path is needed, or if there are
//! unsaved changes, they ask the user before they send the command. The control server runs
//! commands as it receives them, and answers with the outcome.

use bevy::{
    ecs::system::{RegisteredSystemError, SystemInput},
    prelude::*,
};
use distill_bevy::ScriptSource;
pub use distill_protocol::{Command, Outcome};

use crate::{
    files::ClaimError,
    object::{self, Actor, Move},
    output::{self, ExportKind, ExportRequest, SlicesAs},
    ui::editor::Editor,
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

/// Why a command was not carried out, as a sentence for the user.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct CommandError {
    message: String,
    /// Whether the command will work once the steps have run. The same command should then be
    /// sent again.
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

impl From<ClaimError> for CommandError {
    fn from(error: ClaimError) -> Self {
        Self::new(error.to_string())
    }
}

/// Says that a command that was sent as a message could not be carried out, so that this can be
/// shown.
#[derive(Message, Clone, Debug)]
pub struct CommandFailed(pub CommandError);

/// Carries out `command`, which was sent from the app. If it changes the steps, the change is
/// recorded as the user's.
pub fn run(world: &mut World, command: Command) -> Result<Outcome, CommandError> {
    run_by(world, command, Actor::You)
}

/// Carries out `command` for `by`. If it changes the steps, the change is recorded as theirs. If
/// there is an earlier change that has not been recorded yet, such as an edit that settled in
/// the script editor in this frame, it is recorded first, as the user's. Otherwise it would be
/// mistaken for a part of the command.
pub fn run_by(world: &mut World, command: Command, by: Actor) -> Result<Outcome, CommandError> {
    // Put in what is being typed first. Otherwise it would later replace a script that this
    // command has changed.
    if matches!(
        command,
        Command::SetValue { .. } | Command::SetScript { .. }
    ) {
        settle_typing(world);
    }
    note(world, Actor::You);
    let outcome = carry_out(world, command, by);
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

fn carry_out(world: &mut World, command: Command, by: Actor) -> Result<Outcome, CommandError> {
    // Each kind of command has its own system, which is given the content of the command.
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
            ran(world.run_system_cached_with(object::run_file_command, (command, by)))
        }
        Command::SetBoxSize { size } => {
            ran(world.run_system_cached_with(object::set_box_size, size))
        }
        Command::SetSize { size, unit, side } => ran(world.run_system_cached_with(
            object::set_size,
            (size, unit.unwrap_or_default(), side.unwrap_or_default()),
        )),
        Command::ExportMesh {
            dir,
            name,
            format,
            overwrite,
        } => {
            let kind = ExportKind::Mesh(format.unwrap_or_default());
            output::export(world, ExportRequest { dir, name, kind }, by, overwrite)
        }
        Command::ExportSlices {
            dir,
            kind,
            name,
            unzipped,
            overwrite,
        } => {
            let written_as = match unzipped {
                true => SlicesAs::Files,
                false => SlicesAs::OneFile(None),
            };
            let kind = ExportKind::Slices(kind.unwrap_or_default(), written_as);
            output::export(world, ExportRequest { dir, name, kind }, by, overwrite)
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

/// Runs the commands that were sent as messages in this frame, in order.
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
