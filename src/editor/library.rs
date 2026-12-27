//! The window for adding a step. It shows the ready-made and the built-in steps, each with a
//! picture of what it does. Typing a few letters finds a step. It is also possible to add a
//! blank script and write it.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use distill_protocol::Operation;
use strum::IntoEnumIterator;

use super::{
    layout::{Model, draw_editor},
    search::found,
    text_field::text_field,
};
use crate::{
    command::{Command, RunCommand},
    dialog,
    keymap::Action,
    object::{ModelSize, OpenObject},
    operation,
    ready_made::{Category, READY_MADE, ReadyMade, in_words},
};

/// The button that adds a step with a blank script.
pub const BLANK: &str = "Blank script";

const COLUMNS: usize = 5;
const PICTURE: egui::Vec2 = egui::vec2(104.0, 78.0);
/// The space around a card's picture. There is also space for its title under the picture.
const CARD_MARGIN: f32 = 4.0;
const TITLE_HEIGHT: f32 = 22.0;
const GAP: f32 = 8.0;
/// The width of the list of categories.
const CATEGORIES_WIDTH: f32 = 84.0;
/// The height that everything in the window except the cards needs.
const AROUND_CARDS: f32 = 300.0;
/// The largest height of the cards before they scroll.
const CARDS_HEIGHT: f32 = 3.0 * (PICTURE.y + CARD_MARGIN + TITLE_HEIGHT) + 2.0 * GAP;
/// The height that the longest description of a step needs, so that the window's size stays the
/// same.
const ABOUT_HEIGHT: f32 = 84.0;

pub struct LibraryPlugin;

impl Plugin for LibraryPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LibraryWindow>()
            .add_systems(Update, open)
            .add_systems(EguiPrimaryContextPass, draw.after(draw_editor));
    }
}

/// The window, while it is open.
#[derive(Resource, Default)]
struct LibraryWindow(Option<Open>);

struct Open {
    cards: Vec<Card>,
    search: String,
    /// The only category whose steps are shown, or `None` to show all.
    category: Option<Category>,
    /// Which of the cards that were found is picked. Enter adds it.
    picked: usize,
    /// The command for the step that was chosen, until it can be carried out.
    chosen: Option<Command>,
}

/// A step that can be added.
struct Card {
    title: String,
    category: Category,
    does: String,
    when: String,
    picture: egui::TextureHandle,
    adds: Command,
}

/// Opens the window when asked, if there is a pipeline to which a step can be added.
fn open(
    mut actions: MessageReader<Action>,
    mut window: ResMut<LibraryWindow>,
    model: Model,
    mut contexts: EguiContexts,
) -> Result {
    let asked = actions.read().any(|action| *action == Action::AddStep);
    if asked && window.0.is_none() && model.pipeline().is_some() {
        window.0 = Some(Open {
            cards: cards(contexts.ctx_mut()?),
            search: String::new(),
            category: None,
            picked: 0,
            chosen: None,
        });
    }
    Ok(())
}

/// All steps that can be added.
fn cards(ctx: &egui::Context) -> Vec<Card> {
    let ready_made = READY_MADE.iter().map(|step| ready_made_card(ctx, step));
    let built_in = Operation::iter().map(|operation| built_in_card(ctx, operation));
    ready_made.chain(built_in).collect()
}

fn ready_made_card(ctx: &egui::Context, step: &ReadyMade) -> Card {
    Card {
        title: in_words(step.name),
        category: step.category,
        does: step.does(),
        when: step.when(),
        picture: picture(ctx, step.name, step.picture),
        adds: Command::AddStep {
            name: None,
            script: None,
            built_in: None,
            ready_made: Some(step.name.to_string()),
        },
    }
}

fn built_in_card(ctx: &egui::Context, operation: Operation) -> Card {
    let about = operation::about(operation::from_client(operation));
    Card {
        title: about.title.to_string(),
        category: Category::Repair,
        does: about.does.to_string(),
        when: about.when.to_string(),
        picture: picture(ctx, about.title, about.picture),
        adds: Command::AddStep {
            name: None,
            script: None,
            built_in: Some(operation),
            ready_made: None,
        },
    }
}

fn picture(ctx: &egui::Context, name: &str, png: &[u8]) -> egui::TextureHandle {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .expect("the pictures are PNGs")
        .into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &image);
    ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
}

/// Draws the window while it is open, and sends the command for the step that was chosen. For a
/// ready-made step, the command has to wait for the model's size, which is asked for as soon as
/// the window opens.
fn draw(
    mut contexts: EguiContexts,
    mut window: ResMut<LibraryWindow>,
    model: Model,
    object: Option<Res<OpenObject>>,
    mut size: ModelSize,
    mut commands: MessageWriter<RunCommand>,
) -> Result {
    let Some(open) = &mut window.0 else {
        return Ok(());
    };
    let (Some(object), Some(pipeline)) = (object, model.pipeline()) else {
        window.0 = None;
        return Ok(());
    };
    let measuring = (size.of(&object, &pipeline.steps)).is_err_and(|error| error.is_not_ready());
    let ctx = contexts.ctx_mut()?;
    let (chosen, left) = dialog::modal(ctx, "library", dialog::MARGIN, |ui, on_top| {
        contents(ui, open, on_top, model.is_empty())
    });
    open.chosen = open.chosen.take().or(chosen);
    let needs_size = |command: &mut Command| matches!(command, Command::AddStep { ready_made, .. } if ready_made.is_some());
    let ready = open
        .chosen
        .take_if(|command| !(measuring && needs_size(command)));
    if ready.is_some() || left {
        window.0 = None;
    }
    commands.write_batch(ready.map(RunCommand));
    Ok(())
}

/// The search field, the cards that it finds, a description of the one that is picked, and the
/// button for a blank script. Returns the command that adds the chosen step. The keys only apply
/// to this window while it is `on_top`.
fn contents(ui: &mut egui::Ui, open: &mut Open, on_top: bool, empty: bool) -> Option<Command> {
    let card_width = PICTURE.x + 2.0 * CARD_MARGIN;
    let columns = COLUMNS as f32;
    let cards_width = columns * card_width + (columns - 1.0) * GAP;
    // Leave room next to the cards for a scroll bar.
    ui.set_width(CATEGORIES_WIDTH + GAP + cards_width + GAP);
    ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);

    // Do this before the search field takes the keys.
    let (moved, enter) = ui.input_mut(|input| {
        let mut pressed = |key| on_top && input.consume_key(egui::Modifiers::NONE, key);
        let by = [
            (egui::Key::ArrowLeft, -1),
            (egui::Key::ArrowRight, 1),
            (egui::Key::ArrowUp, -(COLUMNS as isize)),
            (egui::Key::ArrowDown, COLUMNS as isize),
        ];
        let moved: isize = by
            .map(|(key, by)| if pressed(key) { by } else { 0 })
            .iter()
            .sum();
        (moved, pressed(egui::Key::Enter))
    });

    ui.label(egui::RichText::new("Add a step").size(15.0).strong());
    let search = egui::TextEdit::singleline(&mut open.search)
        .hint_text("Search")
        .margin(egui::vec2(8.0, 6.0))
        .desired_width(f32::INFINITY);
    let search = text_field(ui, egui::Id::new("step search"), search).response;
    // Do this after drawing the field, so that the key that opened the window is not typed into
    // it.
    if on_top {
        search.request_focus();
    }
    if search.changed() {
        open.picked = 0;
        // Find it in any category.
        open.category = None;
    }

    let category = open.category;
    let cards = (open.cards.iter())
        .filter(|card| category.is_none_or(|category| card.category == category));
    let found = found(
        cards,
        &open.search,
        |card| card.title.clone(),
        |card| format!("{} {}", card.does, card.when),
    );
    let last = found.len().saturating_sub(1);
    let mut picked = open.picked.min(last);
    if let Some(to) = picked.checked_add_signed(moved).filter(|to| *to <= last) {
        picked = to;
    }
    // Show at least one row, however small the app's window is.
    let fits = ui.ctx().content_rect().height() - AROUND_CARDS;
    let cards_height = CARDS_HEIGHT.min(fits.max(PICTURE.y + TITLE_HEIGHT));
    let mut chosen = None;
    let mut category = open.category;
    ui.horizontal_top(|ui| {
        ui.allocate_ui(egui::vec2(CATEGORIES_WIDTH, cards_height), |ui| {
            categories(ui, &mut category);
        });
        egui::ScrollArea::vertical()
            .max_height(cards_height)
            .min_scrolled_height(cards_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    for (row, cards) in found.chunks(COLUMNS).enumerate() {
                        ui.horizontal(|ui| {
                            for (column, card) in cards.iter().enumerate() {
                                let index = row * COLUMNS + column;
                                let response = draw_card(ui, card, index == picked);
                                // Only pick a card when the pointer moves. While it rests on a
                                // card, the keys can still pick another one.
                                if response.hovered() && ui.input(|i| i.pointer.is_moving()) {
                                    picked = index;
                                }
                                if moved != 0 && index == picked {
                                    response.scroll_to_me(None);
                                }
                                if response.clicked() {
                                    chosen = Some(*card);
                                }
                            }
                        });
                    }
                });
            });
    });
    open.picked = picked;
    if category != open.category {
        open.category = category;
        open.picked = 0;
    }

    let picked = found.get(picked).copied();
    ui.allocate_ui(egui::vec2(ui.available_width(), ABOUT_HEIGHT), |ui| {
        ui.set_min_height(ABOUT_HEIGHT);
        match picked {
            _ if open.chosen.is_some() => {
                ui.label("Measuring the model first, for sizes that suit it…");
            }
            Some(card) => {
                ui.label(&card.does);
                ui.label(egui::RichText::new(&card.when).color(dialog::QUIET));
            }
            None => {
                ui.label("Nothing like that yet. Try another word, or write it yourself.");
            }
        }
    });
    let chosen = chosen.or(picked.filter(|_| enter));
    if let Some(card) = chosen {
        return Some(card.adds.clone());
    }

    ui.separator();
    let hint = match empty {
        true => "Write a script of your own, starting with a ball",
        false => "Write a script of your own, starting with one that changes nothing",
    };
    let blank = ui.button(BLANK).on_hover_text(hint).clicked();
    blank.then_some(Command::AddStep {
        name: None,
        script: None,
        built_in: None,
        ready_made: None,
    })
}

/// The categories down the side, to show the steps of only one of them or of all.
fn categories(ui: &mut egui::Ui, shown: &mut Option<Category>) {
    ui.vertical(|ui| {
        ui.set_width(CATEGORIES_WIDTH);
        ui.spacing_mut().item_spacing.y = 2.0;
        for category in std::iter::once(None).chain(Category::iter().map(Some)) {
            let name = category.map_or("All", |category| category.into());
            let row = egui::Button::selectable(*shown == category, name)
                .min_size(egui::vec2(CATEGORIES_WIDTH, 24.0));
            if ui.add(row).clicked() {
                *shown = category;
            }
        }
    });
}

/// A card with its picture and its title below, marked if it is `picked`.
fn draw_card(ui: &mut egui::Ui, card: &Card, picked: bool) -> egui::Response {
    let size = PICTURE + egui::vec2(2.0 * CARD_MARGIN, CARD_MARGIN + TITLE_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &card.title)
    });
    let visuals = ui.visuals();
    let (fill, text) = match picked {
        true => (visuals.selection.bg_fill, visuals.selection.stroke.color),
        false => (visuals.faint_bg_color, visuals.text_color()),
    };
    let painter = ui.painter();
    painter.rect_filled(rect, dialog::ROUNDING, fill);
    let picture = egui::Rect::from_min_size(rect.min + egui::Vec2::splat(CARD_MARGIN), PICTURE);
    let whole = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
    painter.image(card.picture.id(), picture, whole, egui::Color32::WHITE);
    let under = egui::pos2(rect.center().x, (picture.max.y + rect.max.y) / 2.0);
    let font = egui::TextStyle::Button.resolve(ui.style());
    painter.text(under, egui::Align2::CENTER_CENTER, &card.title, font, text);
    response
}
