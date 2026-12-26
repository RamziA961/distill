//! The window a step is added from: the steps that come ready made or built in, each with a
//! picture of what it does, found by typing a few letters of what is wanted; or a blank
//! script to write.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use distill_protocol::Operation;
use strum::IntoEnumIterator;

use super::layout::{Model, draw_editor};
use crate::{
    command::{Command, RunCommand},
    dialog,
    keymap::Action,
    object::{ModelSize, OpenObject},
    operation,
    ready_made::{READY_MADE, ReadyMade},
};

/// The button that adds a step with a script to write.
pub const BLANK: &str = "Blank script";

const COLUMNS: usize = 5;
const PICTURE: egui::Vec2 = egui::vec2(104.0, 78.0);
/// The space around a card's picture, and under it for its title.
const CARD_MARGIN: f32 = 4.0;
const TITLE_HEIGHT: f32 = 22.0;
const GAP: f32 = 8.0;
/// The tallest the cards are before they scroll.
const CARDS_HEIGHT: f32 = 3.4 * (PICTURE.y + TITLE_HEIGHT);
/// Room for what the longest step says of itself, so the window keeps its size.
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
    /// Which of the cards found is picked, for Enter to add.
    picked: usize,
    /// The command for the step chosen, until it can be carried out.
    chosen: Option<Command>,
}

/// A step to add.
struct Card {
    title: String,
    does: String,
    when: String,
    picture: egui::TextureHandle,
    adds: Command,
}

/// Opens the window when asked to, if there is a pipeline to add to.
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
            picked: 0,
            chosen: None,
        });
    }
    Ok(())
}

/// Every step there is to add.
fn cards(ctx: &egui::Context) -> Vec<Card> {
    let ready_made = READY_MADE.iter().map(|step| ready_made_card(ctx, step));
    let built_in = Operation::iter().map(|operation| built_in_card(ctx, operation));
    ready_made.chain(built_in).collect()
}

fn ready_made_card(ctx: &egui::Context, step: &ReadyMade) -> Card {
    let title = step.step_name();
    let (first, rest) = title.split_at(1);
    Card {
        title: first.to_uppercase() + rest,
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

/// Draws the window while it is open, and sends the command for the step chosen. A ready-made
/// step's waits for the model's size, asked for from when the window opens.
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

/// The search, the cards it finds, what the one picked does, and the button for a blank
/// script. Gives the command adding the step chosen. The keys are its own while it is
/// `on_top`.
fn contents(ui: &mut egui::Ui, open: &mut Open, on_top: bool, empty: bool) -> Option<Command> {
    let card_width = PICTURE.x + 2.0 * CARD_MARGIN;
    let columns = COLUMNS as f32;
    ui.set_width(columns * card_width + (columns - 1.0) * GAP);
    ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);

    // Before the search takes them.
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
    let search = ui.add(search);
    // After it is drawn, so the key that opened the window is not typed in it.
    if on_top {
        search.request_focus();
    }
    if search.changed() {
        open.picked = 0;
    }

    let found = found(&open.cards, &open.search);
    let last = found.len().saturating_sub(1);
    let mut picked = open.picked.min(last);
    if let Some(to) = picked.checked_add_signed(moved).filter(|to| *to <= last) {
        picked = to;
    }
    let mut chosen = None;
    egui::ScrollArea::vertical()
        .max_height(CARDS_HEIGHT)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for (row, cards) in found.chunks(COLUMNS).enumerate() {
                ui.horizontal(|ui| {
                    for (column, card) in cards.iter().enumerate() {
                        let index = row * COLUMNS + column;
                        let response = draw_card(ui, card, index == picked);
                        // Only as the pointer moves: resting there, it leaves the keys be.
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
    open.picked = picked;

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

/// The cards with every word of `search` in them, those with all of it in their title first.
fn found<'a>(cards: &'a [Card], search: &str) -> Vec<&'a Card> {
    let search = search.to_lowercase();
    let words: Vec<&str> = search.split_whitespace().collect();
    let has = |text: &str| {
        let text = text.to_lowercase();
        words.iter().all(|word| text.contains(word))
    };
    let (mut titled, told): (Vec<&Card>, Vec<&Card>) = cards
        .iter()
        .filter(|card| has(&format!("{} {} {}", card.title, card.does, card.when)))
        .partition(|card| has(&card.title));
    titled.extend(told);
    titled
}

/// A card's picture with its title under it, marked if it is `picked`.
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
