//! Every action the app's keys can take, in one table: what each is called and its
//! shortcut. Buttons send the same [`Action`] as the keys, so nothing works only by
//! keyboard, and their tooltips and the help overlay read their keys from the table.
//!
//! Keys come in two kinds, so that typing in the editor never takes an action:
//!
//! - App actions hold Ctrl (⌘ on a Mac) and go through egui's shortcuts, which a text field
//!   leaves alone. Undo and redo act only while no text field has the keyboard, as a text
//!   field undoes its own typing with the same keys.
//! - View keys are single keys. They act only while the pointer is over the 3D view and no
//!   text field has the keyboard. They are read from Bevy's keys, as egui does not tell the
//!   numpad from the number row.

use bevy::{input::keyboard::Key as LogicalKey, prelude::*, window::PrimaryWindow};
use bevy_egui::{
    EguiContexts, EguiPrimaryContextPass,
    egui::{self, Key, KeyboardShortcut, ModifierNames, Modifiers},
    input::EguiWantsInput,
};

use crate::{
    camera::{MainCamera, pointer::pointer_over_view},
    command::{Command, RunCommand},
    object::{FileCommand, FileRequest},
};

/// Something the user asks the app to do, by key or by button.
#[derive(Message, Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub enum Action {
    New,
    Open,
    ImportMesh,
    Save,
    SaveAs,
    /// Takes back the last change to the steps.
    Undo,
    /// Puts back the last change undone.
    Redo,
    /// Meshes every computed SDF and writes OBJ and STL files.
    ExportMesh,
    /// Writes every computed SDF as a stack of PNG slices.
    ExportSlices,
    /// Turns and moves the camera to fit everything shown.
    FrameAll,
    ViewFront,
    ViewSide,
    ViewTop,
    /// Shows the source mesh in place of the result, or the result again.
    ShowSource,
    /// Shows or hides the list of controls.
    Help,
}

/// How an action is taken from the keyboard.
#[derive(Clone, Copy, Debug)]
pub enum Keys {
    /// A key with modifiers, through egui; it works wherever the keyboard is.
    App(KeyboardShortcut),
    /// A key on its own, over the 3D view.
    View(KeyCode, &'static str),
    /// A typed character, wherever no text field has the keyboard, on any layout.
    Character(&'static str),
}

/// Each action, its name, and its keys if it has any.
pub const KEYMAP: [(Action, &str, Option<Keys>); 15] = {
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
        (Action::ExportMesh, "Export mesh", app(CTRL, Key::E)),
        (
            Action::ExportSlices,
            "Export slices",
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
            Action::ShowSource,
            "Source mesh",
            Some(Keys::View(KeyCode::KeyM, "M")),
        ),
        (Action::Help, "Controls", Some(Keys::Character("?"))),
    ]
};

/// The mouse's controls, for the help overlay. The camera reads the mouse itself.
pub const MOUSE: [(&str, &str); 3] = [
    ("Orbit", "Left-drag"),
    ("Pan", "Right-drag, middle-drag or Shift + left-drag"),
    ("Zoom to the cursor", "Wheel"),
];

impl Action {
    /// The action's name, as its button shows it.
    pub fn name(self) -> &'static str {
        entry(self).1
    }

    /// The action's keys as text, such as "Ctrl+S", if it has any.
    pub fn keys(self) -> Option<String> {
        entry(self).2.map(keys_text)
    }

    /// The action's name with its keys, for a tooltip: "Save (Ctrl+S)".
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

/// The app actions' shortcuts, those with more modifiers first: egui takes Ctrl+S as
/// pressed when Ctrl+Shift+S is, so Save as must be looked for before Save.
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

/// Sends the actions whose app shortcuts were pressed in the app's window this frame.
fn app_keys(mut contexts: EguiContexts, mut actions: MessageWriter<Action>) -> Result {
    send_shortcuts(contexts.ctx_mut()?, &mut actions);
    Ok(())
}

/// Sends the actions whose app shortcuts were pressed in the window `ctx` draws in.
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

/// Sends the actions whose view keys or characters were pressed this frame.
fn view_keys(
    keys: Res<ButtonInput<KeyCode>>,
    characters: Res<ButtonInput<LogicalKey>>,
    egui: Res<EguiWantsInput>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<&Camera, With<MainCamera>>,
    mut contexts: EguiContexts,
    mut actions: MessageWriter<Action>,
) -> Result {
    // Only the app's own window counts: a script being edited in a window of its own keeps
    // the keyboard there while this one is used.
    let ctx = contexts.ctx_mut()?;
    if !window.focused || ctx.egui_wants_keyboard_input() || ctx.any_popup_open() {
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

/// Passes the file actions on to the open object, to ask for a path or about unsaved
/// changes, and sends the export commands.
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
            Action::ExportMesh => {
                commands.write(RunCommand(Command::ExportMesh {
                    dir: None,
                    name: None,
                }));
                continue;
            }
            Action::ExportSlices => {
                commands.write(RunCommand(Command::ExportSlices {
                    dir: None,
                    kind: None,
                    name: None,
                }));
                continue;
            }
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
        files.write(FileRequest::new(file));
    }
}

fn toggle_help(mut actions: MessageReader<Action>, mut help: ResMut<HelpOpen>) {
    for action in actions.read() {
        if *action == Action::Help {
            help.0 = !help.0;
        }
    }
}

/// The list of controls, in the middle of the window, until it is closed or Escape is
/// pressed.
fn draw_help(mut contexts: EguiContexts, mut help: ResMut<HelpOpen>) -> Result {
    if !help.0 {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    if ctx.input(|input| input.key_pressed(Key::Escape)) {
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
            ui.add_space(4.0);
            ui.weak("Single keys work over the 3D view, while no text field has the keyboard.");
        });
    if !open {
        help.0 = false;
    }
    Ok(())
}

/// Whether `key` only changes what other keys do.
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
        assert!(at(Action::ExportSlices) < at(Action::ExportMesh));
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
