//! The Restore menu. If the app crashes, its unsaved changes are left behind as a copy. The next
//! time the app starts, a notice tells the user, and this menu lets them restore or discard each
//! copy. The copies themselves are looked after by [`crate::recovery`].

use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_egui::egui;
use web_time::SystemTime;

use super::{
    notice::{Kind, Notice, Notices},
    object_window::Waiting,
    theme::Icon,
};
use crate::recovery::{LeftBehind, MOST_KEPT, Recovery};

const MENU: &str = "Restore";
/// The subject of the notice.
const NOTICE: &str = "unsaved changes";
/// How long the notice is shown, in seconds.
const NOTICE_SECONDS: f32 = 10.0;

/// Tells the user when the app starts that changes were left behind.
pub struct RestoreMenuPlugin;

impl Plugin for RestoreMenuPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<LeftBehind>().add_systems(Update, tell);
    }
}

/// Tells the user about copies that were left behind, once for each.
fn tell(mut left_behind: MessageReader<LeftBehind>, mut notices: ResMut<Notices>) {
    for LeftBehind { names } in left_behind.read() {
        notices.show(notice_of(names));
    }
}

/// A notice that there are unsaved changes to the objects with these `names`, and where to find
/// them.
fn notice_of(names: &[Option<String>]) -> Notice {
    let whose = match names {
        [name] => name.clone().unwrap_or_else(|| "an object".to_string()),
        several => format!("{} objects", several.len()),
    };
    Notice {
        about: NOTICE,
        kind: Kind::Reminder,
        text: format!("Unsaved changes to {whose} are under {MENU}"),
        caption: String::new(),
        more: "At the top of the window".to_string(),
        seconds: NOTICE_SECONDS,
    }
}

/// What the menu shows and changes.
#[derive(SystemParam)]
pub struct RestoreMenu<'w> {
    /// This does not exist if there is no place to keep copies.
    recovery: Option<ResMut<'w, Recovery>>,
    waiting: Waiting<'w>,
    notices: ResMut<'w, Notices>,
}

impl RestoreMenu<'_> {
    /// Draws the menu. Each copy can be restored or discarded. The menu is greyed out if there
    /// are none, while one is being restored, and while the window is waiting for the user.
    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let recovery = self.recovery.as_deref_mut();
        let Some(recovery) = recovery.filter(|recovery| !recovery.lost().is_empty()) else {
            ui.add_enabled(false, egui::Button::new(MENU))
                .on_disabled_hover_text("There are no unsaved changes from before");
            return;
        };
        if self.waiting.is_waiting() || recovery.is_restoring() {
            ui.add_enabled(false, egui::Button::new(MENU));
            return;
        }
        let (mut restore, mut discard) = (None, Vec::new());
        ui.menu_button(MENU, |ui| {
            for lost in recovery.lost() {
                ui.horizontal(|ui| {
                    let name = lost.name.as_deref().unwrap_or("Cannot be read");
                    let item = ui.button(format!("{name}, {}", ago(lost.taken)));
                    let item = if lost.saved_since {
                        item.on_hover_text(
                            "The object has been saved since, so these changes may be older \
                             than what is in its file. Save will ask where to put them.",
                        )
                    } else {
                        item
                    };
                    if item.clicked() {
                        restore = Some(lost.copy.clone());
                        ui.close();
                    }
                    let bin = ui.button(Icon::Remove.glyph());
                    if bin.on_hover_text("Discard").clicked() {
                        discard.push(lost.copy.clone());
                    }
                });
            }
            ui.separator();
            if recovery.lost().len() > 1 && ui.button("Discard all").clicked() {
                discard = (recovery.lost().iter())
                    .map(|lost| lost.copy.clone())
                    .collect();
            }
            ui.weak(format!("The last {MOST_KEPT} are kept"));
        });
        if restore.is_some() || !discard.is_empty() {
            // The user has found the menu.
            self.notices.dismiss(NOTICE);
        }
        if let Some(copy) = restore {
            recovery.restore(&copy);
        }
        for copy in discard {
            recovery.discard(copy);
        }
    }
}

/// How long ago `then` was, in words.
fn ago(then: SystemTime) -> String {
    // The clock may have been set back in the meantime.
    let age = SystemTime::now().duration_since(then).unwrap_or_default();
    let minutes = age.as_secs() / 60;
    let (count, unit) = match minutes {
        0 => return "moments ago".into(),
        1..60 => (minutes, "minute"),
        60..1440 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{s} ago")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn how_long_ago_is_said_in_one_unit() {
        for (seconds, said) in [
            (50, "moments ago"),
            (60, "1 minute ago"),
            (3590, "59 minutes ago"),
            (7200, "2 hours ago"),
            (90_000, "1 day ago"),
        ] {
            assert_eq!(ago(SystemTime::now() - Duration::from_secs(seconds)), said);
        }
    }
}
