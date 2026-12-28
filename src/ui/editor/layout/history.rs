//! Undoes and redoes changes to the steps, from the top bar.

use bevy::prelude::*;
use bevy_egui::egui;
use distill_protocol::Command;

use super::Actions;
use crate::{
    action::Action,
    object::{Actor, History},
    ui::theme::Icon,
};

/// The most that the list of changes grows before it scrolls, in logical pixels.
const HISTORY_HEIGHT: f32 = 160.0;

/// The buttons for undo and redo, each with the name of the change that it applies to.
pub(super) fn undo_buttons(
    ui: &mut egui::Ui,
    history: &History,
    requests: &mut MessageWriter<Action>,
) {
    for (action, icon, entry) in [
        (Action::Undo, Icon::Undo, history.to_undo()),
        (Action::Redo, Icon::Redo, history.to_redo()),
    ] {
        let keys = action.keys().unwrap_or_default();
        let hint = match entry {
            Some(entry) => format!("{}: {} ({keys})", action.name(), entry.change),
            None => format!("Nothing to {}", action.name().to_lowercase()),
        };
        let button = ui
            .add_enabled(entry.is_some(), egui::Button::new(icon.glyph()))
            .on_hover_text(&hint)
            .on_disabled_hover_text(hint);
        if button.clicked() {
            requests.write(action);
        }
    }
}

/// A menu with all changes, newest first. Those made by an agent are marked. Clicking a change
/// undoes or redoes others until the steps are as that change left them.
pub(super) fn menu(ui: &mut egui::Ui, history: &History, actions: &mut Actions) {
    ui.menu_button(Icon::History.glyph(), |ui| changes(ui, history, actions))
        .response
        .on_hover_text("Changes to the steps");
}

fn changes(ui: &mut egui::Ui, history: &History, actions: &mut Actions) {
    if history.entries().next().is_none() {
        ui.weak("No changes yet");
        return;
    }
    let done = history.entries().filter(|(_, done)| *done).count();
    egui::ScrollArea::vertical()
        .max_height(HISTORY_HEIGHT)
        .show(ui, |ui| {
            for (index, (entry, in_effect)) in history.entries().enumerate().rev() {
                let mut text = egui::RichText::new(&entry.change);
                if !in_effect {
                    text = text.weak().strikethrough();
                }
                let latest = index + 1 == done;
                ui.horizontal(|ui| {
                    if entry.by == Actor::Agent {
                        ui.weak("agent");
                    }
                    let row = ui
                        .selectable_label(latest, text)
                        .on_hover_text("Go back or forward to just after this change");
                    if row.clicked() {
                        let (command, times) = if index + 1 < done {
                            (Command::Undo, done - index - 1)
                        } else {
                            (Command::Redo, index + 1 - done)
                        };
                        actions.commands.extend(std::iter::repeat_n(command, times));
                    }
                });
            }
        });
}
