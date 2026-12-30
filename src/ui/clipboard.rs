//! Pastes text where there is no key press to do it, such as from a menu. The text is read from
//! the clipboard, for which a browser may have to ask the user first, and is then given to the
//! field that asked for it.

use bevy::{
    prelude::*,
    tasks::{Task, block_on, poll_once},
};
use bevy_egui::{EguiClipboard, EguiContext, egui};

use crate::ui::notice::{Kind, Notice, Notices};

#[cfg(target_family = "wasm")]
mod browser;

/// Reads the clipboard for whichever field asks for it.
pub struct ClipboardPlugin;

impl Plugin for ClipboardPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(target_family = "wasm")]
        app.add_systems(Startup, browser::keep_clipboard_keys);
        app.init_resource::<Reading>()
            .add_systems(Update, (start_reading, hand_over).chain());
    }
}

/// The clipboard while it is being read, and the field that it is for.
#[derive(Resource, Default)]
struct Reading(Option<(Entity, egui::Id, Task<Contents>)>);

/// The clipboard's text, or why it cannot be read.
type Contents = Result<String, String>;

/// Where `ctx` stores which field asked for the clipboard's content, until reading starts.
fn asked_id() -> egui::Id {
    egui::Id::new("paste asked for")
}

fn event_id(field: egui::Id) -> egui::Id {
    field.with("event to come")
}

/// Pastes the clipboard's content into `field`, once it has been read.
pub fn paste_in(ctx: &egui::Context, field: egui::Id) {
    ctx.data_mut(|data| data.insert_temp(asked_id(), Some(field)));
}

/// Has `field` handle `event` the next time it is drawn, as if a key had been pressed there.
/// This only happens if it is still the field being typed in.
pub fn send_to(ctx: &egui::Context, field: egui::Id, event: egui::Event) {
    ctx.data_mut(|data| data.insert_temp(event_id(field), Some(event)));
    ctx.request_repaint();
}

/// The event that was sent to `field`, which is about to be drawn.
pub fn take_sent(ctx: &egui::Context, field: egui::Id) -> Option<egui::Event> {
    ctx.data_mut(|data| data.remove_temp::<Option<_>>(event_id(field)))
        .flatten()
}

fn start_reading(
    mut contexts: Query<(Entity, &mut EguiContext)>,
    mut clipboard: ResMut<EguiClipboard>,
    mut reading: ResMut<Reading>,
) {
    for (entity, mut context) in &mut contexts {
        let asked = (context.get_mut()).data_mut(|data| data.remove_temp::<Option<_>>(asked_id()));
        if let Some(field) = asked.flatten() {
            reading.0 = Some((entity, field, read(&mut clipboard)));
        }
    }
}

fn hand_over(
    mut contexts: Query<&mut EguiContext>,
    mut reading: ResMut<Reading>,
    mut notices: ResMut<Notices>,
) {
    let Some((entity, field, task)) = &mut reading.0 else {
        return;
    };
    let Some(contents) = block_on(poll_once(task)) else {
        return;
    };
    match contents {
        // The window in which this was asked for may have been closed.
        Ok(text) => {
            if let Ok(mut context) = contexts.get_mut(*entity) {
                send_to(context.get_mut(), *field, egui::Event::Paste(text));
            }
        }
        Err(why) => notices.show(Notice {
            about: "clipboard",
            kind: Kind::Reminder,
            text: "Could not read the clipboard. Try Ctrl+V.".to_string(),
            caption: String::new(),
            more: why,
            seconds: 8.0,
        }),
    }
    reading.0 = None;
}

#[cfg(target_family = "wasm")]
fn read(_: &mut EguiClipboard) -> Task<Contents> {
    browser::read()
}

#[cfg(not(any(target_family = "wasm", test)))]
fn read(clipboard: &mut EguiClipboard) -> Task<Contents> {
    let text = clipboard.get_text().ok_or_else(String::new);
    bevy::tasks::IoTaskPool::get().spawn(async { text })
}

/// What tests paste, in place of what is on the user's clipboard.
#[cfg(test)]
pub const ON_CLIPBOARD: &str = "// from the clipboard";

#[cfg(test)]
fn read(_: &mut EguiClipboard) -> Task<Contents> {
    bevy::tasks::IoTaskPool::get().spawn(async { Ok(ON_CLIPBOARD.to_string()) })
}
