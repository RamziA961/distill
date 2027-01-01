//! What other programs can ask of the running app, and what it answers.
//!
//! The app has a *control server*, through which agents and scripts change the open object and look
//! at it. This crate has its methods, with the parameters and the result of each. The app and its
//! clients both use these types, so they cannot disagree about them. How the two are connected is
//! up to `distill_local`.
//!
//! A client sends a [`Request`], which names one of the methods in [`method`], and gets an
//! [`Answer`]. To change the open object, the method is [`method::COMMAND`], and its parameters are
//! a [`Command`].
//!
//! # These docs are also read by agents
//!
//! The types of parameters and results have JSON schemas, which contain their doc comments. The MCP
//! server gives these to agents to describe its tools. A change to a comment on such a type is
//! therefore a change to what agents are told.

use schemars::{JsonSchema, SchemaGenerator, generate::SchemaSettings};
use serde_json::Value;

mod command;
mod library;
mod measure;
mod mesh;
mod message;
mod paths;
mod shape;
mod status;
mod view;
mod work;

pub use command::{
    Command, CommandKind, CommandSchema, Effect, LengthUnit, MeshFormat, NewValue, Outcome, Side,
    SliceKind, ValueUnit, command_schemas,
};
pub use library::{Library, LibraryModule, LibraryStep};
pub use measure::{Hit, MEASURE_LIMIT, MeasureParams, Measurement, Ray, Region, Size};
pub use mesh::MeshReport;
pub use message::{Answer, Refusal, Request};
pub use paths::Paths;
pub use shape::{Base, LEVELS, Level, PIECES_TOLD, Piece, Shape};
pub use status::{
    Bounds, Coarsened, CompileError, Grid, ModelStatus, ModuleStatus, ObjectStatus, Operation,
    Parameter, PipelineStatus, Sides, Status, StatusParams, StepStatus,
};
pub use view::{
    Axis, CameraParams, CameraState, Lighting, PreviewMode, RenderParams, Screenshot,
    ScreenshotParams, SectionParams, SectionState, Subject, ViewParams, ViewState,
};
pub use work::{Finished, Progress, StartParams, WaitForSteps, Work};

/// The control server's methods.
pub mod method {
    /// Gives the app's status. Takes [`crate::StatusParams`] and answers with [`crate::Status`].
    pub const STATUS: &str = "distill/status";
    /// Carries out a [`crate::Command`] and answers with its [`crate::Outcome`]. For an export, this
    /// only says that it has started. To hear how it ends, use [`START`].
    pub const COMMAND: &str = "distill/command";
    /// Calls another method when its turn comes, after everything else that was started before.
    /// Takes [`crate::StartParams`] and answers at once with [`crate::Work`]. The work goes on by
    /// itself, whether or not anyone asks about it.
    pub const START: &str = "distill/start";
    /// Says how far work has got that [`START`] has started. Takes [`crate::Work`] and answers with
    /// [`crate::Progress`]. If the work failed, the answer is the error. It can be asked again after
    /// the work is done, until the app has done a few hundred other things.
    pub const WORK: &str = "distill/work";
    /// Cancels work that was started with [`START`]. Takes [`crate::Work`] and answers with nothing.
    ///
    /// Work that has not begun yet is dropped. Of the work that has begun, only an export can be
    /// cancelled, and it may still finish if its files are already being made. To find out how the work
    /// ended, ask [`WORK`]. It answers with the error [`crate::CANCELLED`] if the work was cancelled.
    pub const CANCEL: &str = "distill/cancel";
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

/// The error code for a command that the app cannot carry out until something else is done, such
/// as the steps or another export. [`method::START`] waits for that by itself.
pub const NOT_READY: i16 = 3;

/// The error code for work that was cancelled before it was done.
pub const CANCELLED: i16 = 4;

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
