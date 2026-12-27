//! What clients can ask of the running distill app, and what it answers: the control server's
//! methods with their parameters and results, and the commands that change the open object. The
//! app and its clients use these same types, so a client can never describe a method differently
//! from how the app reads it.
//!
//! Every type has a JSON schema, made from its doc comments. Clients use it to describe what
//! they can send; an MCP server, for example, lists its tools with it.

use schemars::{JsonSchema, SchemaGenerator, generate::SchemaSettings};
use serde_json::Value;

mod command;
#[cfg(not(target_family = "wasm"))]
pub mod connection;
mod library;
mod measure;
mod paths;
#[cfg(not(target_family = "wasm"))]
pub mod settings;
mod shape;
mod status;
mod view;

pub use command::{
    Command, CommandKind, CommandSchema, Effect, MeshFormat, NewValue, Outcome, SliceKind,
    command_schemas,
};
pub use library::{Library, LibraryModule, LibraryStep};
pub use measure::{Hit, MEASURE_LIMIT, MeasureParams, Measurement, Ray, Region};
pub use paths::Paths;
pub use shape::{Base, LEVELS, Level, PIECES_TOLD, Piece, Shape};
pub use status::{
    Bounds, Coarsened, CompileError, Grid, ModelStatus, ObjectStatus, Operation, Parameter,
    PipelineStatus, Sides, Status, StatusParams, StepStatus,
};
pub use view::{
    Axis, CameraParams, CameraState, Lighting, PreviewMode, RenderParams, Screenshot,
    ScreenshotParams, SectionParams, SectionState, Subject, ViewParams, ViewState,
};

/// The control server's methods.
pub mod method {
    /// Gives the app's status. Takes [`crate::StatusParams`] and answers with [`crate::Status`].
    pub const STATUS: &str = "distill/status";
    /// Carries out a [`crate::Command`] and answers with its [`crate::Outcome`].
    pub const COMMAND: &str = "distill/command";
    /// Writes a picture of the window to a PNG. Takes [`crate::ScreenshotParams`] and answers
    /// with [`crate::Screenshot`].
    pub const SCREENSHOT: &str = "distill/screenshot";
    /// Renders only the 3D scene, from a separate camera framed on a subject. Takes
    /// [`crate::RenderParams`] and answers with [`crate::Screenshot`].
    pub const RENDER: &str = "distill/render";
    /// Sets or reads how the preview draws the result, and its section. Takes
    /// [`crate::ViewParams`] and answers with [`crate::ViewState`].
    pub const VIEW: &str = "distill/view";
    /// Gives the library modules that scripts import, for a script's author. Takes nothing and
    /// answers with [`crate::Library`].
    pub const LIBRARY: &str = "distill/library";
    /// Measures the model as the whole pipeline, or one of its steps, leaves it: how far the
    /// solid extends within regions, where rays meet its surface, and the distance at points.
    /// Takes [`crate::MeasureParams`] and answers with [`crate::Measurement`].
    pub const MEASURE: &str = "distill/measure";
    /// Moves the orbit camera. Takes [`crate::CameraParams`] and answers with
    /// [`crate::CameraState`].
    pub const CAMERA: &str = "distill/camera";
    /// Does a keymap action, given by name, as its key or button would. Answers with nothing.
    pub const ACTION: &str = "distill/action";
}

/// The error code for a command that the app could not carry out. The message says why.
pub const COMMAND_FAILED: i16 = 1;

/// The error code for a request that the app cannot do in its current state, such as a render
/// with no object open. The message says why.
pub const REFUSED: i16 = 2;

/// The error code for a command that the app cannot carry out until the steps have run, such as
/// one that starts from the result's size. Send the command again until it succeeds.
pub const NOT_READY: i16 = 3;

/// The JSON schema of `T`, with every type it uses written out in place, for clients that need a
/// schema in one piece.
pub fn schema<T: JsonSchema>() -> Value {
    generator().into_root_schema_for::<T>().to_value()
}

fn generator() -> SchemaGenerator {
    SchemaSettings::draft2020_12()
        .with(|settings| settings.inline_subschemas = true)
        .into_generator()
}
