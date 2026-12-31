//! What the app shows when it opens with nothing: a dialog with a card for each way to begin. It
//! goes away once an object is open, whoever opened it. If the user closes it, it does not come
//! back until the next start, as the File menu can open, start and import too. If the GPU cannot
//! show any model, the dialog says so instead.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use distill_bevy::FieldsUnavailable;

use crate::{
    object::{
        FileCommand, OpenObject, cannot_show,
        examples::{EXAMPLES, Example},
    },
    recovery::Recovery,
    ui::{
        dialog,
        object_window::{FileRequest, OpenExample},
        theme::{self, Art, Button, ChoiceCard, INFO, Icon, ROUNDING, padding, picture, space},
    },
};

const WIDTH: f32 = 424.0;
const CARD: egui::Vec2 = egui::vec2((WIDTH - space::MEDIUM) / 2.0, 116.0);
const EXAMPLE_CARD: egui::Vec2 = egui::vec2((WIDTH - 2.0 * space::MEDIUM) / 3.0, 164.0);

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
    Open(Page),
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    /// The ways to begin.
    Start,
    Examples,
}

/// What the user picked in the dialog.
#[derive(Clone, Copy)]
enum Picked {
    File(FileCommand),
    Example(&'static Example),
    Page(Page),
}

/// A way to begin.
struct Card {
    icon: Icon,
    title: &'static str,
    about: &'static str,
    picks: Picked,
}

const CARDS: [Card; 4] = [
    Card {
        icon: Icon::OpenFile,
        title: "Open an object",
        about: "Go on with an object that you saved as a .distill file.",
        picks: Picked::File(FileCommand::Open),
    },
    Card {
        icon: Icon::NewObject,
        title: "Start a blank object",
        about: "Begin with nothing, and build a shape from steps.",
        picks: Picked::File(FileCommand::New),
    },
    Card {
        icon: Icon::ImportMesh,
        title: "Import a mesh",
        about: "Hollow, cut or texture a model from an OBJ, STL or glTF file.",
        picks: Picked::File(FileCommand::ImportMesh),
    },
    Card {
        icon: Icon::Examples,
        title: "See examples",
        about: "Open a finished object to look into and change.",
        picks: Picked::Page(Page::Examples),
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
        StartDialog::Open(_) => return,
        StartDialog::Waiting => match recovery.map_or(Some(false), |found| found.has_news()) {
            None => return,
            Some(true) => StartDialog::Closed,
            Some(false) => StartDialog::Open(Page::Start),
        },
    };
    *dialog = next;
}

fn draw(
    mut contexts: EguiContexts,
    mut dialog: ResMut<StartDialog>,
    mut files: MessageWriter<FileRequest>,
    mut examples: MessageWriter<OpenExample>,
    mut pictures: Local<Vec<egui::TextureHandle>>,
    unavailable: Option<Res<FieldsUnavailable>>,
) -> Result {
    let StartDialog::Open(page) = *dialog else {
        pictures.clear();
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    if let Some(why) = unavailable.as_deref().and_then(cannot_show) {
        if dialog::show_error(ctx, &format!("Cannot show models: {why}")) {
            *dialog = StartDialog::Closed;
        }
        return Ok(());
    }
    if page == Page::Examples && pictures.is_empty() {
        pictures.extend((EXAMPLES.iter()).map(|one| picture(ctx, one.name, one.picture)));
    }
    let (picked, left) = dialog::modal(ctx, "start", |ui, _| {
        ui.set_width(WIDTH);
        theme::spaced(ui);
        match page {
            Page::Start => start(ui),
            Page::Examples => choose_example(ui, &pictures),
        }
    });
    // After a pick, the dialog stays until the object is open, as the user can still cancel the
    // choice of a file.
    match picked {
        Some(Picked::File(command)) => _ = files.write(FileRequest(command)),
        Some(Picked::Example(example)) => _ = examples.write(OpenExample(example)),
        Some(Picked::Page(page)) => *dialog = StartDialog::Open(page),
        None if left => {
            *dialog = match page {
                Page::Start => StartDialog::Closed,
                Page::Examples => StartDialog::Open(Page::Start),
            }
        }
        None => {}
    }
    Ok(())
}

/// Draws the ways to begin, and returns what the user picked.
fn start(ui: &mut egui::Ui) -> Option<Picked> {
    theme::title(ui, "Welcome to distill");
    let cards = CARDS.each_ref().map(|card| Choice {
        art: Art::Icon(card.icon),
        title: card.title,
        about: card.about,
        tag: None,
        picks: card.picks,
    });
    choices(ui, "How do you want to start?", CARD, &cards)
}

/// Draws the examples with their `pictures`, and returns what the user picked.
fn choose_example(ui: &mut egui::Ui, pictures: &[egui::TextureHandle]) -> Option<Picked> {
    theme::title(ui, "Examples");
    let cards: Vec<_> = (EXAMPLES.iter().zip(pictures))
        .map(|(example, picture)| Choice {
            art: Art::Picture(picture.id()),
            title: example.title,
            about: example.about,
            tag: Some(example.category.label()),
            picks: Picked::Example(example),
        })
        .collect();
    let picked = choices(
        ui,
        "Each opens as a copy of your own.",
        EXAMPLE_CARD,
        &cards,
    );
    let back = ui
        .horizontal(|ui| ui.add(Button::secondary("Back")).clicked())
        .inner;
    let back = back.then_some(Picked::Page(Page::Start));
    picked.or(back)
}

/// A card to pick.
struct Choice {
    art: Art,
    title: &'static str,
    about: &'static str,
    /// A short label drawn over the card's art, such as the category of an example.
    tag: Option<&'static str>,
    picks: Picked,
}

/// Adds `card` to `ui` and writes `tag` over the top-right corner of its art.
fn tagged_card(ui: &mut egui::Ui, card: ChoiceCard, tag: &str) -> egui::Response {
    let art = card.art_rect(ui.style());
    let response = ui.add(card);
    let art = art.translate(response.rect.min.to_vec2());
    let font = egui::TextStyle::Body.resolve(ui.style());
    let tag = ui
        .painter()
        .layout_no_wrap(tag.to_owned(), font, INFO.on_fill);
    let size = tag.size() + 2.0 * padding::TAG;
    let place = egui::Rect::from_min_size(egui::pos2(art.max.x - size.x, art.min.y), size);
    let painter = ui.painter();
    painter.rect_filled(place, ROUNDING, INFO.fill);
    painter.galley(place.min + padding::TAG, tag, INFO.on_fill);
    response
}

/// Draws `cards` of this `size`, as many in a row as fit, and below them what the one under the
/// pointer is for, or `otherwise`. Returns what the user picked.
fn choices(
    ui: &mut egui::Ui,
    otherwise: &str,
    size: egui::Vec2,
    cards: &[Choice],
) -> Option<Picked> {
    let in_a_row = ((WIDTH + space::MEDIUM) / (size.x + space::MEDIUM)).round() as usize;
    let mut picked = None;
    let mut about = otherwise;
    for row in cards.chunks(in_a_row) {
        ui.horizontal(|ui| {
            for card in row {
                let choice = ChoiceCard::new(size, card.art, card.title);
                let response = match card.tag {
                    Some(tag) => tagged_card(ui, choice, tag),
                    None => ui.add(choice),
                };
                if response.hovered() || response.has_focus() {
                    about = card.about;
                }
                if response.clicked() {
                    picked = Some(card.picks);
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
