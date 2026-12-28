//! The pieces that panels and dialogs are built from.

use bevy_egui::egui;

use super::{
    BUTTON_HEIGHT, ERROR, HUGE_ICON_SIZE, Icon, PRIMARY, ROUNDING, ROW_HEIGHT, Role, SECONDARY,
    SUCCESS, TITLE_SIZE, WARNING, padding, space, surface, text,
};

/// The least width of a button that ends a dialog, in logical pixels.
const BUTTON_WIDTH: f32 = 84.0;

/// What a message is about, which gives it its colour and icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Something failed.
    Error,
    /// Something may be wrong.
    Warning,
    /// Something has been done.
    Done,
}

impl Tone {
    /// The colours of the message.
    pub fn role(self) -> Role {
        match self {
            Self::Error => ERROR,
            Self::Warning => WARNING,
            Self::Done => SUCCESS,
        }
    }

    /// The icon in front of the message.
    pub fn icon(self) -> Icon {
        match self {
            Self::Error | Self::Warning => Icon::Failed,
            Self::Done => Icon::Done,
        }
    }
}

/// Puts the usual space between the things in `ui`. Dialogs and cards start with this.
pub fn spaced(ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing = egui::Vec2::splat(space::MEDIUM);
}

/// The title of a dialog.
pub fn title(ui: &mut egui::Ui, text: &str) {
    let text = egui::RichText::new(text).size(TITLE_SIZE).strong();
    ui.add(egui::Label::new(text).wrap());
}

/// An explanation.
pub fn quiet(ui: &mut egui::Ui, text: &str) {
    let text = egui::RichText::new(text).color(text::QUIET);
    ui.add(egui::Label::new(text).wrap());
}

/// Says `text` in a box, which is as wide as `ui`.
pub fn message(ui: &mut egui::Ui, tone: Tone, text: &str) {
    messages(ui, tone, [(text, "")]);
}

/// Says several things in one box. Each is a text, and an explanation that is shown when the
/// pointer is over it, unless it is empty. Only the icons have the colour of the `tone`, so that
/// the text stays easy to read.
pub fn messages<'a>(
    ui: &mut egui::Ui,
    tone: Tone,
    messages: impl IntoIterator<Item = (&'a str, &'a str)>,
) {
    boxed(ui, tone.role().tint(), padding::BOX, |ui| {
        for (text, more) in messages {
            let row = ui.horizontal_top(|ui| {
                let icon = egui::RichText::new(tone.icon().glyph()).color(tone.role().color);
                ui.add(egui::Label::new(icon).selectable(false));
                // Text that is selectable takes the pointer, and the explanation would not show.
                let selectable = more.is_empty();
                ui.add(egui::Label::new(text).selectable(selectable).wrap());
            });
            if !more.is_empty() {
                row.response.on_hover_text(more);
            }
        }
    });
}

/// Shows `contents` on a background of its own, which has the tint of `role`.
pub fn card(ui: &mut egui::Ui, role: Role, contents: impl FnOnce(&mut egui::Ui)) {
    boxed(ui, role.tint(), padding::CARD, contents);
}

/// What a card that can be picked shows above its name.
#[derive(Clone, Copy)]
pub enum Art {
    Icon(Icon),
    /// A square picture, which fills the width of the card.
    Picture(egui::TextureId),
}

/// A card of this `size` to click, with `art` above its `name`. While the pointer is over it, or
/// the keyboard has picked it, it has the colour of what the user most likely wants.
pub fn choice_card(ui: &mut egui::Ui, size: egui::Vec2, art: Art, name: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    let is_picked = response.hovered() || response.has_focus();
    let role = if is_picked { PRIMARY } else { SECONDARY };
    let painter = ui.painter();
    painter.rect_filled(rect, ROUNDING, role.fill);
    let name_font = egui::TextStyle::Button.resolve(ui.style());
    let art_size = match art {
        Art::Icon(_) => HUGE_ICON_SIZE,
        Art::Picture(_) => size.x - 2.0 * space::SMALL,
    };
    let top = rect.center().y - (art_size + space::MEDIUM + name_font.size) / 2.0;
    let place = egui::Rect::from_center_size(
        egui::pos2(rect.center().x, top + art_size / 2.0),
        egui::Vec2::splat(art_size),
    );
    match art {
        Art::Icon(icon) => {
            _ = painter.text(
                place.center(),
                egui::Align2::CENTER_CENTER,
                icon.glyph(),
                egui::FontId::proportional(art_size),
                role.on_fill,
            )
        }
        Art::Picture(picture) => {
            egui::Image::new((picture, place.size()))
                .corner_radius(ROUNDING)
                .paint_at(ui, place);
        }
    }
    ui.painter().text(
        place.center_bottom() + egui::vec2(0.0, space::MEDIUM),
        egui::Align2::CENTER_TOP,
        name,
        name_font,
        role.on_fill,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Shows `contents`, which is code to read or to copy, on a dark background.
pub fn code_box(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui)) {
    boxed(ui, surface::SUNKEN, padding::BOX, contents);
}

fn boxed(
    ui: &mut egui::Ui,
    fill: egui::Color32,
    margin: f32,
    contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::new()
        .fill(fill)
        .corner_radius(ROUNDING)
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            spaced(ui);
            contents(ui);
        });
}

/// A row that shows the page called `name`, and is marked if it is the one shown. It is as wide
/// as `ui`. Returns whether it was clicked.
pub fn tab(ui: &mut egui::Ui, shown: bool, name: &str) -> bool {
    // The empty space after the name keeps it on the left of the wide button.
    let row = egui::Button::selectable(shown, name)
        .right_text("")
        .min_size(egui::vec2(ui.available_width(), ROW_HEIGHT));
    let row = ui.add(row);
    // Without this, the empty text is part of the name that screen readers say.
    row.widget_info(|| {
        let kind = egui::WidgetType::SelectableLabel;
        egui::WidgetInfo::selected(kind, true, shown, name)
    });
    row.clicked()
}

/// The button that the user most likely wants, with a filled background. Returns whether it was
/// clicked.
pub fn main_button(ui: &mut egui::Ui, text: &str) -> bool {
    add_button(ui, filled(text, PRIMARY))
}

/// The main button of a panel, which is as wide as the panel. Returns whether it was clicked.
pub fn wide_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    let size = egui::vec2(ui.available_width(), BUTTON_HEIGHT);
    let button = filled(text, PRIMARY).corner_radius(ROUNDING).min_size(size);
    // This keeps the text in the middle.
    ui.vertical_centered_justified(|ui| ui.add_enabled(enabled, button).clicked())
        .inner
}

/// A button for another choice. Returns whether it was clicked.
pub fn button(ui: &mut egui::Ui, text: &str) -> bool {
    add_button(ui, egui::Button::new(text))
}

/// A button for a choice that loses something. Returns whether it was clicked.
pub fn losing_button(ui: &mut egui::Ui, text: &str) -> bool {
    let text = egui::RichText::new(text).color(ERROR.color);
    add_button(ui, egui::Button::new(text))
}

/// A button with the colours of `role`.
fn filled(text: &str, role: Role) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(text).color(role.on_fill)).fill(role.fill)
}

fn add_button(ui: &mut egui::Ui, button: egui::Button) -> bool {
    let size = egui::vec2(BUTTON_WIDTH, BUTTON_HEIGHT);
    ui.add(button.corner_radius(ROUNDING).min_size(size))
        .clicked()
}

/// Gives egui the picture in `png` to draw. It is kept for as long as the handle is.
pub fn picture(ctx: &egui::Context, name: &str, png: &[u8]) -> egui::TextureHandle {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .expect("the pictures are PNGs")
        .into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &image);
    ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
}
