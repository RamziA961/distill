//! All actions that can be taken with the app's keys, in one table with their names and
//! shortcuts. Buttons send the same [`Action`] as the keys, so nothing can only be done with the
//! keyboard. The tooltips and the help overlay get their keys from this table.
//!
//! There are two kinds of keys, so that typing in the editor never triggers an action:
//!
//! - App actions use Ctrl (⌘ on a Mac) and go through egui's shortcuts, which text fields do not
//!   use. Undo and redo only work while no text field has the keyboard, because a text field
//!   uses the same keys to undo typing.
//! - View keys are single keys. They only work while the pointer is over the 3D view and no text
//!   field has the keyboard. They are read from Bevy's keys, because egui does not distinguish
//!   the numpad from the number row.
//!
//! Neither kind works while a dialog is open, because the keys are then meant for the dialog.

use bevy::{input::keyboard::Key as LogicalKey, prelude::*, window::PrimaryWindow};
use bevy_egui::{
    EguiContexts, EguiPrimaryContextPass,
    egui::{self, Key, KeyboardShortcut, ModifierNames, Modifiers},
    input::EguiWantsInput,
};

use crate::{
    command::{Command, RunCommand},
    object::FileCommand,
    ui::{dialog, object_window::FileRequest, theme::space},
    view::camera::{MainCamera, pointer::pointer_over_view},
};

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

/// How to trigger an action from the keyboard.
#[derive(Clone, Copy, Debug)]
pub enum Keys {
    /// A key with modifiers, handled by egui. It works wherever the keyboard focus is.
    App(KeyboardShortcut),
    /// A single key, which works over the 3D view.
    View(KeyCode, &'static str),
    /// A typed character, which works on any keyboard layout while no text field has the
    /// keyboard.
    Character(&'static str),
}

/// Each action with its name, and its keys if it has any.
pub const KEYMAP: [(Action, &str, Option<Keys>); 19] = {
    const fn app(modifiers: Modifiers, key: Key) -> Option<Keys> {
        Some(Keys::App(KeyboardShortcut::new(modifiers, key)))
    }
    const CTRL: Modifiers = Modifiers::COMMAND;
    const CTRL_SHIFT: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
    [
        (Action::New, "New", app(CTRL, Key::N)),
        (Action::Open, "Open…", app(CTRL, Key::O)),
        (Action::ImportMesh, "Import mesh…", None),
        (Action::Save, "Save", app(CTRL, Key::S)),
        (Action::SaveAs, "Save as…", app(CTRL_SHIFT, Key::S)),
        (Action::Undo, "Undo", app(CTRL, Key::Z)),
        (Action::Redo, "Redo", app(CTRL_SHIFT, Key::Z)),
        (Action::Export, "Export", app(CTRL, Key::E)),
        (
            Action::ExportSlices,
            "Export slices…",
            app(CTRL_SHIFT, Key::E),
        ),
        (
            Action::FrameAll,
            "Frame all",
            Some(Keys::View(KeyCode::KeyF, "F")),
        ),
        (
            Action::ViewFront,
            "Front view",
            Some(Keys::View(KeyCode::Numpad1, "Numpad 1")),
        ),
        (
            Action::ViewSide,
            "Side view",
            Some(Keys::View(KeyCode::Numpad3, "Numpad 3")),
        ),
        (
            Action::ViewTop,
            "Top view",
            Some(Keys::View(KeyCode::Numpad7, "Numpad 7")),
        ),
        (
            Action::AddStep,
            "Add step",
            Some(Keys::View(KeyCode::KeyA, "A")),
        ),
        (
            Action::ShowSource,
            "Source mesh",
            Some(Keys::View(KeyCode::KeyM, "M")),
        ),
        (Action::ConnectAgent, "Connect an agent…", None),
        (Action::Size, "Size", None),
        (Action::Settings, "Settings…", None),
        (Action::Help, "Controls", Some(Keys::Character("?"))),
    ]
};

/// The mouse controls, for the help overlay. The camera reads the mouse itself.
pub const MOUSE: [(&str, &str); 3] = [
    ("Orbit", "Left-drag"),
    ("Pan", "Right-drag, middle-drag or Shift + left-drag"),
    ("Zoom to the cursor", "Wheel"),
];

impl Action {
    /// The name of the action, as shown on its button.
    pub fn name(self) -> &'static str {
        entry(self).1
    }

    /// The keys of the action as text, such as "Ctrl+S", if it has any.
    pub fn keys(self) -> Option<String> {
        entry(self).2.map(keys_text)
    }

    /// The name of the action with its keys, for a tooltip: "Save (Ctrl+S)".
    pub fn hint(self) -> String {
        match self.keys() {
            Some(keys) => format!("{} ({keys})", self.name().trim_end_matches('…')),
            None => self.name().trim_end_matches('…').to_string(),
        }
    }
}

fn entry(action: Action) -> &'static (Action, &'static str, Option<Keys>) {
    KEYMAP
        .iter()
        .find(|(entry, ..)| *entry == action)
        .expect("every action is in the keymap")
}

fn keys_text(keys: Keys) -> String {
    match keys {
        Keys::App(shortcut) => shortcut.format(&ModifierNames::NAMES, cfg!(target_os = "macos")),
        Keys::View(_, name) | Keys::Character(name) => name.to_string(),
    }
}

/// The shortcuts of the app actions, starting with those that have the most modifiers. For egui,
/// Ctrl+S also counts as pressed when Ctrl+Shift+S is, so Save As has to be checked before Save.
fn app_shortcuts() -> Vec<(Action, KeyboardShortcut)> {
    let mut shortcuts: Vec<_> = KEYMAP
        .iter()
        .filter_map(|(action, _, keys)| match keys {
            Some(Keys::App(shortcut)) => Some((*action, *shortcut)),
            _ => None,
        })
        .collect();
    shortcuts.sort_by_key(|(_, shortcut)| std::cmp::Reverse(modifier_count(shortcut.modifiers)));
    shortcuts
}

fn modifier_count(modifiers: Modifiers) -> usize {
    [
        modifiers.alt,
        modifiers.ctrl,
        modifiers.shift,
        modifiers.mac_cmd,
        modifiers.command,
    ]
    .into_iter()
    .filter(|held| *held)
    .count()
}

/// Whether the help overlay is shown.
#[derive(Resource, Debug, Default)]
pub struct HelpOpen(pub bool);

pub struct KeymapPlugin;

impl Plugin for KeymapPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<Action>()
            .init_resource::<HelpOpen>()
            .add_systems(Update, (view_keys, file_actions, toggle_help).chain())
            .add_systems(EguiPrimaryContextPass, (app_keys, draw_help));
    }
}

/// Sends the actions whose app shortcuts were pressed in the app's window in this frame, unless
/// a dialog is open there.
fn app_keys(mut contexts: EguiContexts, mut actions: MessageWriter<Action>) -> Result {
    let ctx = contexts.ctx_mut()?;
    if !dialog::is_open(ctx) {
        send_shortcuts(ctx, &mut actions);
    }
    Ok(())
}

/// Sends the actions whose app shortcuts were pressed in the window in which `ctx` draws.
pub fn send_shortcuts(ctx: &egui::Context, actions: &mut MessageWriter<Action>) {
    let shortcuts = app_shortcuts();
    let typing = ctx.egui_wants_keyboard_input();
    ctx.input_mut(|input| {
        for (action, shortcut) in &shortcuts {
            if typing && matches!(action, Action::Undo | Action::Redo) {
                continue;
            }
            if input.consume_shortcut(shortcut) {
                actions.write(*action);
            }
        }
    });
}

/// Sends the actions whose view keys or characters were pressed in this frame.
fn view_keys(
    keys: Res<ButtonInput<KeyCode>>,
    characters: Res<ButtonInput<LogicalKey>>,
    egui: Res<EguiWantsInput>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<&Camera, With<MainCamera>>,
    mut contexts: EguiContexts,
    mut actions: MessageWriter<Action>,
) -> Result {
    // Only consider the app's main window. If a script is being edited in a separate window,
    // that window keeps its own keyboard focus while the main one is used.
    let ctx = contexts.ctx_mut()?;
    let taken = ctx.egui_wants_keyboard_input() || ctx.any_popup_open() || dialog::is_open(ctx);
    if !window.focused || taken {
        return Ok(());
    }
    let modified = keys.get_pressed().any(|key| is_modifier(*key));
    let over_view = pointer_over_view(&window, &camera, &egui);
    for (action, _, keys_) in &KEYMAP {
        let pressed = match keys_ {
            Some(Keys::View(key, _)) => over_view && !modified && keys.just_pressed(*key),
            Some(Keys::Character(text)) => {
                characters.just_pressed(LogicalKey::Character((*text).into()))
            }
            _ => false,
        };
        if pressed {
            actions.write(*action);
        }
    }
    Ok(())
}

/// Passes the file actions on to the open object, which may ask for a path or about unsaved
/// changes. Actions that need neither are sent as commands.
fn file_actions(
    mut actions: MessageReader<Action>,
    mut files: MessageWriter<FileRequest>,
    mut commands: MessageWriter<RunCommand>,
) {
    for action in actions.read() {
        let file = match action {
            Action::New => FileCommand::New,
            Action::Open => FileCommand::Open,
            Action::ImportMesh => FileCommand::ImportMesh,
            Action::Save => FileCommand::Save,
            Action::SaveAs => FileCommand::SaveAs,
            Action::Undo => {
                commands.write(RunCommand(Command::Undo));
                continue;
            }
            Action::Redo => {
                commands.write(RunCommand(Command::Redo));
                continue;
            }
            _ => continue,
        };
        files.write(FileRequest(file));
    }
}

fn toggle_help(mut actions: MessageReader<Action>, mut help: ResMut<HelpOpen>) {
    for action in actions.read() {
        if *action == Action::Help {
            help.0 = !help.0;
        }
    }
}

/// The list of controls in the middle of the window. It is shown until it is closed or Escape is
/// pressed.
fn draw_help(mut contexts: EguiContexts, mut help: ResMut<HelpOpen>) -> Result {
    if !help.0 {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    if !dialog::is_open(ctx) && ctx.input(|input| input.key_pressed(Key::Escape)) {
        help.0 = false;
        return Ok(());
    }
    let mut open = true;
    egui::Window::new("Controls")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Grid::new("controls")
                .num_columns(2)
                .spacing([24.0, 4.0])
                .striped(true)
                .show(ui, |ui| {
                    for (_, name, keys) in &KEYMAP {
                        let Some(keys) = keys else { continue };
                        ui.label(name.trim_end_matches('…'));
                        ui.monospace(keys_text(*keys));
                        ui.end_row();
                    }
                    for (name, input) in MOUSE {
                        ui.label(name);
                        ui.monospace(input);
                        ui.end_row();
                    }
                });
            ui.add_space(space::SMALL);
            ui.weak("Single keys work over the 3D view, while no text field has the keyboard.");
        });
    if !open {
        help.0 = false;
    }
    Ok(())
}

/// Whether `key` only modifies what other keys do.
fn is_modifier(key: KeyCode) -> bool {
    matches!(
        key,
        KeyCode::ShiftLeft
            | KeyCode::ShiftRight
            | KeyCode::ControlLeft
            | KeyCode::ControlRight
            | KeyCode::AltLeft
            | KeyCode::AltRight
            | KeyCode::Meta
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_has_one_entry() {
        for (action, ..) in &KEYMAP {
            let count = KEYMAP.iter().filter(|(other, ..)| other == action).count();
            assert_eq!(count, 1, "{action:?}");
        }
    }

    #[test]
    fn no_two_actions_share_keys() {
        let texts: Vec<_> = KEYMAP
            .iter()
            .filter_map(|(_, _, keys)| keys.map(keys_text))
            .collect();
        for text in &texts {
            assert_eq!(
                texts.iter().filter(|other| *other == text).count(),
                1,
                "{text}"
            );
        }
    }

    #[test]
    fn shortcuts_with_more_modifiers_are_looked_for_first() {
        let order: Vec<_> = app_shortcuts()
            .into_iter()
            .map(|(action, _)| action)
            .collect();
        let at = |action| order.iter().position(|a| *a == action).unwrap();
        assert!(at(Action::SaveAs) < at(Action::Save));
        assert!(at(Action::ExportSlices) < at(Action::Export));
    }

    #[test]
    fn app_actions_hold_a_modifier() {
        for (action, _, keys) in &KEYMAP {
            if let Some(Keys::App(shortcut)) = keys {
                assert!(!shortcut.modifiers.is_none(), "{action:?} could be typed");
            }
        }
    }

    #[test]
    fn hints_name_the_action_and_its_keys() {
        assert_eq!(Action::FrameAll.hint(), "Frame all (F)");
        assert_eq!(Action::ImportMesh.hint(), "Import mesh");
    }
}
