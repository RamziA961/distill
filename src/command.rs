//! Everything that can be done to the open object, as data: opening, importing and saving
//! it, exporting it, and editing its pipeline. A [`Command`] says all it needs, with no
//! dialog or question left to ask, and [`run`] is the one place each is carried out,
//! answering with an [`Outcome`] or why it could not be done.
//!
//! The pipeline window and the keys send commands as messages, run once a frame; what goes
//! wrong is shown as an error. Asking for a path or about unsaved changes is theirs, done
//! before the command is sent. The control server runs commands as it receives them and
//! answers with the outcome. Commands deserialize from JSON such as
//! `{"command": "set_enabled", "step": 1, "enabled": false}`; steps are counted from 0.

use std::path::PathBuf;

use bevy::{
    ecs::system::{RegisteredSystemError, SystemInput},
    prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::{object, output, output::SnapshotType};

pub struct CommandPlugin;

impl Plugin for CommandPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<Command>()
            .add_message::<CommandFailed>()
            .add_systems(Update, run_sent);
    }
}

#[derive(Message, Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    /// Opens the object file at `path` in place of the open object. Refused while the open
    /// object has unsaved changes, unless they are to be discarded.
    Open {
        path: PathBuf,
        #[serde(default)]
        discard_unsaved: bool,
    },
    /// Imports the OBJ mesh at `path` as a new object with no steps, as [`Command::Open`]
    /// does.
    Import {
        path: PathBuf,
        #[serde(default)]
        discard_unsaved: bool,
    },
    /// Saves the object at `path`, given the object file's extension if it lacks it, or
    /// where it was last saved.
    Save {
        #[serde(default)]
        path: Option<PathBuf>,
    },
    /// Meshes the result and writes it as OBJ and STL into `dir`, or a new folder in
    /// `temp/`.
    ExportMesh {
        #[serde(default)]
        dir: Option<PathBuf>,
    },
    /// Writes the result as PNG slices of `kind`, or the kind picked in the pipeline
    /// window, into `dir` or a new folder in `temp/`.
    ExportSlices {
        #[serde(default)]
        dir: Option<PathBuf>,
        #[serde(default)]
        kind: Option<SnapshotType>,
    },
    /// Adds a step at the end, named "step N" and with a blank script unless given them.
    AddStep {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        script: Option<String>,
    },
    RemoveStep {
        step: usize,
    },
    /// Moves a step to `to`, the steps between shifting along.
    MoveStep {
        step: usize,
        to: usize,
    },
    /// Switches a step on or off; a step off passes its input through.
    SetEnabled {
        step: usize,
        enabled: bool,
    },
    /// Names a step; an empty name leaves it going by its script's file.
    RenameStep {
        step: usize,
        name: String,
    },
    /// Replaces a step's script. It compiles over the next frames; its errors are in the
    /// pipeline's status.
    SetScript {
        step: usize,
        script: String,
    },
    /// Sets one of a step's parameters, or puts it back to its default when `value` is
    /// left out.
    SetValue {
        step: usize,
        name: String,
        #[serde(default)]
        value: Option<f64>,
    },
    /// Shows a step's output in the preview, or the result when `step` is left out.
    Preview {
        #[serde(default)]
        step: Option<usize>,
    },
}

/// What a command did, for whoever sent it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Outcome {
    Done,
    /// The step added.
    Step {
        step: usize,
    },
    Saved {
        path: PathBuf,
    },
    /// The files written, and the folder they are in.
    Written {
        dir: PathBuf,
        files: Vec<PathBuf>,
    },
}

/// Why a command was not carried out, in a sentence for the user.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{0}")]
pub struct CommandError(pub String);

impl CommandError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// A command sent as a message that could not be carried out, to be shown.
#[derive(Message, Clone, Debug)]
pub struct CommandFailed(pub CommandError);

/// Carries out `command`.
pub fn run(world: &mut World, command: Command) -> Result<Outcome, CommandError> {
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
        Command::Open { .. } | Command::Import { .. } | Command::Save { .. } => {
            ran(world.run_system_cached_with(object::run_file_command, command))
        }
        Command::ExportMesh { dir } => ran(world.run_system_cached_with(output::export_mesh, dir)),
        Command::ExportSlices { dir, kind } => {
            ran(world.run_system_cached_with(output::export_slices, (dir, kind)))
        }
        Command::AddStep { .. }
        | Command::RemoveStep { .. }
        | Command::MoveStep { .. }
        | Command::SetEnabled { .. }
        | Command::RenameStep { .. }
        | Command::SetScript { .. }
        | Command::SetValue { .. }
        | Command::Preview { .. } => ran(world.run_system_cached_with(object::edit_steps, command)),
    }
}

/// Runs the commands sent as messages this frame, in order.
fn run_sent(world: &mut World) {
    let sent: Vec<Command> = world.resource_mut::<Messages<Command>>().drain().collect();
    for command in sent {
        if let Err(error) = run(world, command) {
            error!("{error}");
            world.write_message(CommandFailed(error));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(json: &str) -> Command {
        serde_json::from_str(json).unwrap_or_else(|error| panic!("{json}: {error}"))
    }

    #[test]
    fn commands_read_from_json() {
        assert_eq!(
            read(r#"{"command": "set_enabled", "step": 1, "enabled": false}"#),
            Command::SetEnabled {
                step: 1,
                enabled: false
            }
        );
        assert_eq!(read(r#"{"command": "save"}"#), Command::Save { path: None });
        assert_eq!(
            read(r#"{"command": "export_slices", "kind": "signed_distance"}"#),
            Command::ExportSlices {
                dir: None,
                kind: Some(SnapshotType::SignedDistance)
            }
        );
        assert_eq!(
            read(r#"{"command": "preview"}"#),
            Command::Preview { step: None }
        );
    }

    #[test]
    fn unknown_commands_and_fields_are_refused() {
        assert!(serde_json::from_str::<Command>(r#"{"command": "explode"}"#).is_err());
        assert!(
            serde_json::from_str::<Command>(r#"{"command": "remove_step", "stpe": 1}"#).is_err()
        );
    }

    #[test]
    fn outcomes_write_as_plain_json() {
        let json = |outcome| serde_json::to_string(&outcome).unwrap();
        assert_eq!(json(Outcome::Done), "null");
        assert_eq!(json(Outcome::Step { step: 2 }), r#"{"step":2}"#);
    }
}
