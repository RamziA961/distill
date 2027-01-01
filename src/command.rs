//! Carries out commands, such as "add a step" or "save". There is a [`Command`] for everything that
//! can be done to the open object. The panels, the keys, the command line and connected agents send
//! the same ones, so a change works in the same way wherever it was asked for.
//!
//! A command contains all that is needed to carry it out, so it never has to ask the user anything.
//! The UI asks for a path, or about unsaved changes, before it sends one.
//!
//! There are two ways to send a command. The panels and keys write a [`RunCommand`] message, which
//! runs in the same frame, and the user is shown an error if it fails. Code that needs the answer
//! calls [`run`] or [`run_by`], and gets an [`Outcome`] or the reason why it failed.
//! The outcome of an agent's export only says that it has started.

use bevy::{
    ecs::system::{RegisteredSystemError, SystemInput},
    prelude::*,
};
use distill_protocol::{Command, Outcome};

use crate::{
    error::UserError,
    object::{self, Actor, Move, NewObject, NewStep, StepEdit, operation},
    output::{self, ExportKind, ExportRequest, Exported, SlicesAs},
};

/// Carries out the commands that are sent as a [`RunCommand`].
pub struct CommandPlugin;

impl Plugin for CommandPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<RunCommand>()
            .add_message::<CommandFailed>()
            .add_systems(Update, run_sent);
    }
}

/// A command to run in this frame, from a panel or a key.
#[derive(Message, Clone, Debug)]
pub struct RunCommand(pub Command);

/// Says that a command that was sent as a message could not be carried out, so that this can be
/// shown.
#[derive(Message, Clone, Debug)]
pub struct CommandFailed(pub UserError);

/// Carries out `command`, which was sent from the app. If it changes the steps, the change is
/// recorded as the user's.
pub fn run(world: &mut World, command: Command) -> Result<Outcome, UserError> {
    run_by(world, command, Actor::You)
}

/// Carries out `command` for `by`. If it changes the steps, the change is recorded as theirs. If
/// there is an earlier change that has not been recorded yet, such as an edit that settled in
/// the script editor in this frame, it is recorded first, as the user's. Otherwise it would be
/// mistaken for a part of the command.
pub fn run_by(world: &mut World, command: Command, by: Actor) -> Result<Outcome, UserError> {
    // Put in what is being typed first. Otherwise it would later replace a text that this
    // command has changed, or be missing when a removed step or module is brought back.
    if matches!(
        command,
        Command::SetValue { .. }
            | Command::SetScript { .. }
            | Command::RemoveStep { .. }
            | Command::SetModule { .. }
            | Command::RenameModule { .. }
            | Command::RemoveModule { .. }
    ) {
        settle_typing(world);
    }
    note(world, Actor::You);
    let outcome = carry_out(world, command, by);
    note(world, by);
    outcome
}

fn settle_typing(world: &mut World) {
    if let Err(error) = world.run_system_cached(object::settle_typing) {
        error!("What was typed could not be put in: {error}");
    }
}

fn note(world: &mut World, by: Actor) {
    if let Err(error) = world.run_system_cached_with(object::note_changes, by) {
        error!("The change could not be noted: {error}");
    }
}

/// Calls the function that does what `command` asks, and turns what it returns into an [`Outcome`].
/// Those functions belong to the object and the exports, which do not know about commands.
fn carry_out(world: &mut World, command: Command, by: Actor) -> Result<Outcome, UserError> {
    let edit = match command {
        Command::New {
            size,
            discard_unsaved,
        } => return replace_object(world, NewObject::Blank { size }, discard_unsaved),
        Command::Open {
            path,
            discard_unsaved,
        } => return replace_object(world, NewObject::File(path), discard_unsaved),
        Command::Import {
            path,
            discard_unsaved,
        } => return replace_object(world, NewObject::Mesh(path), discard_unsaved),
        Command::Save { path, overwrite } => {
            let path = ran(world.run_system_cached_with(object::save_open, (path, by, overwrite)))?;
            return Ok(Outcome::Saved { path });
        }
        Command::SetBoxSize { size } => {
            return done(world.run_system_cached_with(object::set_box_size, size));
        }
        Command::SetSize { size, unit, side } => {
            let size = (size, unit.unwrap_or_default(), side.unwrap_or_default());
            return done(world.run_system_cached_with(object::set_size, size));
        }
        Command::ExportMesh {
            dir,
            name,
            format,
            sharp_edges,
            overwrite,
        } => {
            let format = format.unwrap_or_default();
            let kind = ExportKind::Mesh {
                format,
                sharp_edges,
            };
            let request = ExportRequest { dir, name, kind };
            return export(world, request, by, overwrite);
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
            let request = ExportRequest { dir, name, kind };
            return export(world, request, by, overwrite);
        }
        Command::Undo => {
            let undone = ran(world.run_system_cached_with(object::move_history, Move::Undo))?;
            return Ok(Outcome::Undone { undone });
        }
        Command::Redo => {
            let redone = ran(world.run_system_cached_with(object::move_history, Move::Redo))?;
            return Ok(Outcome::Redone { redone });
        }
        Command::Preview { step } => {
            return done(world.run_system_cached_with(object::preview_step, step));
        }
        Command::SetScript { step, script } => {
            return done(world.run_system_cached_with(object::set_script, (step, script)));
        }
        Command::AddModule { name, text } => {
            let module = ran(world.run_system_cached_with(object::add_module, (name, text)))?;
            return Ok(Outcome::Module { module });
        }
        Command::SetModule { name, text } => {
            return done(world.run_system_cached_with(object::set_module, (name, text)));
        }
        Command::RenameModule { name, to } => {
            return done(world.run_system_cached_with(object::rename_module, (name, to)));
        }
        Command::RemoveModule { name } => {
            return done(world.run_system_cached_with(object::remove_module, name));
        }
        Command::SetValue { values } => {
            return done(world.run_system_cached_with(object::set_values, values));
        }
        Command::AddStep {
            name,
            script,
            built_in,
            ready_made,
        } => {
            let new = match (script, built_in, ready_made) {
                (None, Some(operation), None) => {
                    NewStep::BuiltIn(operation::from_client(operation))
                }
                (None, None, Some(ready_made)) => NewStep::ReadyMade(ready_made),
                (script, None, None) => NewStep::Script(script),
                _ => {
                    return Err(UserError::new(
                        "Give one of `script`, `built_in` and `ready_made`.",
                    ));
                }
            };
            let step = ran(world.run_system_cached_with(object::add_step, (new, name)))?;
            return Ok(Outcome::Step { step });
        }
        Command::RemoveStep { step } => StepEdit::Remove(step),
        Command::MoveStep { step, to } => StepEdit::Move(step, to),
        Command::SetEnabled { step, enabled } => StepEdit::SetEnabled(step, enabled),
        Command::RenameStep { step, name } => StepEdit::Rename(step, name),
    };
    done(world.run_system_cached_with(object::edit_steps, edit))
}

/// Exports what `request` asks for. For an agent, this only starts the export, so that the window
/// keeps drawing for the user. The outcome has its number in [`output::AgentExports`].
fn export(
    world: &mut World,
    request: ExportRequest,
    by: Actor,
    overwrite: bool,
) -> Result<Outcome, UserError> {
    match by {
        Actor::You => output::export(world, request).map(Outcome::from),
        Actor::Agent => {
            let export = output::start_for_agent(world, request, overwrite)?;
            Ok(Outcome::Exporting { export })
        }
    }
}

/// Opens or starts `new` in place of the open object.
fn replace_object(
    world: &mut World,
    new: NewObject,
    discard_unsaved: bool,
) -> Result<Outcome, UserError> {
    done(world.run_system_cached_with(object::replace_open, (new, discard_unsaved)))
}

/// The result of asking Bevy to run a system. The outer error means that Bevy could not run it at
/// all, and the inner one that it ran, but could not do what was asked.
type Ran<I, T> = Result<Result<T, UserError>, RegisteredSystemError<I, Result<T, UserError>>>;

/// Makes a single result of the two in [`Ran`], so that `?` can be used on it.
fn ran<I: SystemInput, T>(result: Ran<I, T>) -> Result<T, UserError> {
    result.map_err(|error| UserError::new(format!("The command could not run: {error}")))?
}

/// The same as [`ran`], for a system that returns nothing if it worked.
fn done<I: SystemInput>(result: Ran<I, ()>) -> Result<Outcome, UserError> {
    ran(result).map(|()| Outcome::Done)
}

impl From<Exported> for Outcome {
    fn from(exported: Exported) -> Self {
        match exported {
            Exported::Files {
                dir,
                files,
                about_size,
                meshes,
            } => Self::Written {
                dir,
                files,
                about_size,
                meshes,
            },
            Exported::Slices { dir, count } => Self::Slices { dir, count },
        }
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
