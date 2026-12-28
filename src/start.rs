//! What the app shows when it opens with nothing: a dialog with a card for each way to begin. It
//! goes away once an object is open, whoever opened it. If the user closes it, it does not come
//! back, as the File menu has the same choices.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};

use crate::{
    dialog,
    editor::Icon,
    object::{FileCommand, FileRequest, OpenObject},
    recovery::Recovery,
    theme::{self, space},
};

const CARD: egui::Vec2 = egui::vec2(208.0, 116.0);
const IN_A_ROW: usize = 2;

/// Shows the dialog when the app starts. This is only added if the app has nothing else to start
/// with.
pub struct StartPlugin;

impl Plugin for StartPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<StartDialog>()
            .add_systems(Update, follow)
            .add_systems(EguiPrimaryContextPass, draw);
    }
}

#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
enum StartDialog {
    /// It is not known yet whether changes were left behind by a crash.
    #[default]
    Waiting,
    Open,
    Closed,
}

/// A way to begin.
struct Card {
    icon: Icon,
    title: &'static str,
    about: &'static str,
    /// What the card does, or `None` if it cannot be used yet.
    command: Option<FileCommand>,
}

const CARDS: [Card; 4] = [
    Card {
        icon: Icon::OpenFile,
        title: "Open an object",
        about: "Go on with an object that you saved as a .distill file.",
        command: Some(FileCommand::Open),
    },
    Card {
        icon: Icon::NewObject,
        title: "Start a blank object",
        about: "Begin with nothing, and build a shape from steps.",
        command: Some(FileCommand::New),
    },
    Card {
        icon: Icon::ImportMesh,
        title: "Import a mesh",
        about: "Hollow, cut or texture a model from an OBJ, STL or glTF file.",
        command: Some(FileCommand::ImportMesh),
    },
    Card {
        icon: Icon::Examples,
        title: "See examples",
        about: "Coming soon: finished objects to look into and change.",
        command: None,
    },
];

/// Opens the dialog once it is known that there is nothing else to show, and closes it once an
/// object is open. If the app has just told the user about changes that were left behind, the
/// dialog stays away, because it would cover the notice and the menu to restore them.
fn follow(
    mut dialog: ResMut<StartDialog>,
    object: Option<Res<OpenObject>>,
    recovery: Option<Res<Recovery>>,
) {
    let next = match *dialog {
        StartDialog::Closed => return,
        _ if object.is_some() => StartDialog::Closed,
        StartDialog::Open => return,
        StartDialog::Waiting => match recovery.map_or(Some(false), |found| found.has_news()) {
            None => return,
            Some(true) => StartDialog::Closed,
            Some(false) => StartDialog::Open,
        },
    };
    *dialog = next;
}

fn draw(
    mut contexts: EguiContexts,
    mut dialog: ResMut<StartDialog>,
    mut requests: MessageWriter<FileRequest>,
) -> Result {
    if *dialog != StartDialog::Open {
        return Ok(());
    }
    let (picked, left) = dialog::modal(contexts.ctx_mut()?, "start", |ui, _| contents(ui));
    // After a pick, the dialog stays until the object is open, as the user can still cancel the
    // choice of a file.
    requests.write_batch(picked.map(FileRequest));
    if left {
        *dialog = StartDialog::Closed;
    }
    Ok(())
}

/// Draws the cards, and below them what the one under the pointer does. Returns the command of
/// the card that was clicked.
fn contents(ui: &mut egui::Ui) -> Option<FileCommand> {
    ui.set_width(CARD.x * IN_A_ROW as f32 + space::MEDIUM * (IN_A_ROW - 1) as f32);
    theme::spaced(ui);
    theme::title(ui, "Welcome to distill");
    let mut picked = None;
    let mut about = "How do you want to start?";
    for row in CARDS.chunks(IN_A_ROW) {
        ui.horizontal(|ui| {
            for card in row {
                let shown = ui.add_enabled_ui(card.command.is_some(), |ui| {
                    theme::choice_card(ui, CARD, card.icon, card.title)
                });
                let response = shown.inner;
                // The pointer can also be over a card that cannot be used.
                if response.contains_pointer() || response.has_focus() {
                    about = card.about;
                }
                if response.clicked() {
                    picked = card.command;
                }
            }
        });
    }
    // This has room for two lines, so that the dialog keeps its height.
    let height = 2.0 * ui.text_style_height(&egui::TextStyle::Body);
    ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
        ui.set_min_height(height);
        theme::quiet(ui, about);
    });
    picked
}
