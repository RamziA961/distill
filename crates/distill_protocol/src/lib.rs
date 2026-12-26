//! What can be asked of the running distill app and what it answers: the control server's
//! methods, their parameters and results, and the commands that change the open object.
//! The app reads and writes these types, and its clients use the same ones, so a client
//! can never describe a method differently from how the app reads it.
//!
//! Every type has a JSON schema, from its doc comments, for clients that describe what
//! they can send, such as an MCP server listing its tools.

use schemars::{JsonSchema, SchemaGenerator, generate::SchemaSettings};
use serde_json::Value;

mod command;
mod library;
mod measure;
mod shape;
mod status;
mod view;

pub use command::{
    Command, CommandKind, CommandSchema, Effect, MeshFormat, NewValue, Outcome, SliceKind,
    command_schemas,
};
pub use library::{Library, LibraryModule, LibraryStep};
pub use measure::{Hit, MEASURE_LIMIT, MeasureParams, Measurement, Ray, Region};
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
    /// [`crate::Status`] of the app: [`crate::StatusParams`] to [`crate::Status`].
    pub const STATUS: &str = "distill/status";
    /// Carries out a [`crate::Command`] and answers with its [`crate::Outcome`].
    pub const COMMAND: &str = "distill/command";
    /// Writes the window to a PNG: [`crate::ScreenshotParams`] to [`crate::Screenshot`].
    pub const SCREENSHOT: &str = "distill/screenshot";
    /// Renders the 3D scene alone from a camera of its own, framed on a subject:
    /// [`crate::RenderParams`] to [`crate::Screenshot`].
    pub const RENDER: &str = "distill/render";
    /// How the preview draws the result, and its section: [`crate::ViewParams`] to
    /// [`crate::ViewState`].
    pub const VIEW: &str = "distill/view";
    /// The library modules scripts import, for a script author: nothing to
    /// [`crate::Library`].
    pub const LIBRARY: &str = "distill/library";
    /// Measures the model as the pipeline, or one of its steps, leaves it: the solid's
    /// extent within regions, where rays meet its surface, and the distance at points.
    /// [`crate::MeasureParams`] to [`crate::Measurement`].
    pub const MEASURE: &str = "distill/measure";
    /// Moves the orbit camera: [`crate::CameraParams`] to [`crate::CameraState`].
    pub const CAMERA: &str = "distill/camera";
    /// Takes a keymap action by name, as its key or button would; answers nothing.
    pub const ACTION: &str = "distill/action";
}

/// The error code of a command the app could not carry out; its message says why.
pub const COMMAND_FAILED: i16 = 1;

/// The error code of a request the app cannot do as things stand, such as a render with no
/// object open; its message says why.
pub const REFUSED: i16 = 2;

/// The error code of a command the app cannot carry out until the steps have run, such as one
/// that starts from the result's size: send it again until it can.
pub const NOT_READY: i16 = 3;

/// The JSON schema of `T` with every type it uses written out in place, for clients that
/// take a schema whole.
pub fn schema<T: JsonSchema>() -> Value {
    generator().into_root_schema_for::<T>().to_value()
}

fn generator() -> SchemaGenerator {
    SchemaSettings::draft2020_12()
        .with(|settings| settings.inline_subschemas = true)
        .into_generator()
}
