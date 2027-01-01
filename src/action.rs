//! What the user can ask the app to do with a key or a button, such as "save" or "show the front".
//! Pressing one sends an [`Action`] as a message, and the part of the app that it is for reads it.
//! An agent can send all of them except "save", for which it has a command.
//!
//! An action is only a wish: "save" may first have to ask where to. Once everything is known, a
//! change to the object is made with a [`distill_protocol::Command`].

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
    /// Opens the window for adding a step or a module.
    Add,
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
