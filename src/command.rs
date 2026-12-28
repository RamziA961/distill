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
    error::UserError,
    object::{self, Actor, Editing, Move, NewObject, NewStep, StepEdit, operation},
    output::{self, ExportKind, ExportRequest, Exported, SlicesAs},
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
    if world.contains_resource::<Editing>() {
        world.resource_scope(|world, mut editing: Mut<Editing>| {
            if let Some(mut sources) = world.get_resource_mut::<Assets<ScriptSource>>() {
                editing.flush(&mut sources);
            }
        });
    }
}

fn note(world: &mut World, by: Actor) {
    if let Err(error) = world.run_system_cached_with(object::note_changes, by) {
        error!("The change could not be noted: {error}");
    }
}

/// Takes `command` apart, and calls the function that does it. The object and the exports do not
/// know about commands, so what they return is turned into an [`Outcome`] here.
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
            overwrite,
        } => {
            let kind = ExportKind::Mesh(format.unwrap_or_default());
            let request = ExportRequest { dir, name, kind };
            return output::export(world, request, by, overwrite).map(Outcome::from);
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
            return output::export(world, request, by, overwrite).map(Outcome::from);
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

/// Opens or starts `new` in place of the open object.
fn replace_object(
    world: &mut World,
    new: NewObject,
    discard_unsaved: bool,
) -> Result<Outcome, UserError> {
    done(world.run_system_cached_with(object::replace_open, (new, discard_unsaved)))
}

/// What a system returned that carries out a part of a command, or why it could not run.
type Ran<I, T> = Result<Result<T, UserError>, RegisteredSystemError<I, Result<T, UserError>>>;

fn ran<I: SystemInput, T>(result: Ran<I, T>) -> Result<T, UserError> {
    result.map_err(|error| UserError::new(format!("The command could not run: {error}")))?
}

/// The same as [`ran`], for a system that has nothing to say if it worked.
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
            } => Self::Written {
                dir,
                files,
                about_size,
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
