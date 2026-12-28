//! What the user can ask the app to do. The keys and buttons in [`crate::ui`] send an [`Action`],
//! as an agent also can, and whatever part of the app it is for carries it out. That part does not
//! need to know where it came from.

use bevy::prelude::*;

/// Something that the user asks the app to do, with a key or a button.
#[derive(Message, Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub enum Action {
    New,
    Open,
    ImportMesh,
    Save,
    SaveAs,
    /// Undoes the last change to the steps.
    Undo,
    /// Brings back the last change that was undone.
    Redo,
    /// Opens the Export panel with the format that was last picked, or closes it.
    Export,
    /// Opens the Export panel with PNG slices picked.
    ExportSlices,
    /// Turns and moves the camera so that everything that is shown fits.
    FrameAll,
    ViewFront,
    ViewSide,
    ViewTop,
    /// Opens the window for adding a step.
    AddStep,
    /// Shows the source mesh in place of the result, or the result again.
    ShowSource,
    /// Opens the dialog for the model's size in reality.
    Size,
    /// Opens the page that explains how to connect an agent.
    ConnectAgent,
    /// Opens the page for the settings.
    Settings,
    /// Shows or hides the list of controls.
    Help,
}
