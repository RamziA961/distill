//! The changes made to the steps, in the pipeline window.

use bevy::prelude::*;
use bevy_egui::egui;

use super::Actions;
use crate::{
    command::Command,
    keymap::Action,
    object::{Actor, History},
};

/// How tall the list of changes grows before it scrolls, in logical pixels.
const HISTORY_HEIGHT: f32 = 160.0;

/// Undo and redo, naming the change each would make, and the list of changes, newest first,
/// each marked when an agent made it. Clicking one undoes or redoes the changes after it, or
/// up to it, so the steps are as it left them.
pub(super) fn changes(
    ui: &mut egui::Ui,
    history: &History,
    requests: &mut MessageWriter<Action>,
    actions: &mut Actions,
) {
    ui.separator();
    ui.horizontal(|ui| {
        for (action, entry) in [
            (Action::Undo, history.to_undo()),
            (Action::Redo, history.to_redo()),
        ] {
            let keys = action
                .keys()
                .map(|keys| format!(" ({keys})"))
                .unwrap_or_default();
            let hint = match entry {
                Some(entry) => format!("{}: {}{keys}", action.name(), entry.change),
                None => format!("Nothing to {}", action.name().to_lowercase()),
            };
            let button = ui
                .add_enabled(entry.is_some(), egui::Button::new(action.name()).small())
                .on_hover_text(hint);
            if button.clicked() {
                requests.write(action);
            }
        }
    });
    let count = history.entries().count();
    if count == 0 {
        return;
    }
    let done = history.entries().filter(|(_, done)| *done).count();
    egui::CollapsingHeader::new(format!("History ({count})"))
        .id_salt("history")
        .show(ui, |ui| {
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
        });
}
