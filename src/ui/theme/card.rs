//! Cards: a box around related contents, and a card that the user can pick.

use bevy_egui::egui;

use super::{HUGE_ICON_SIZE, Icon, PRIMARY, ROUNDING, Role, SECONDARY, padding, space};

/// A box that groups related controls and information, with the tint of `role`:
/// `ui.add(Card::new(INFO, |ui| { ui.label("Card content"); }))`.
#[must_use = "it is only drawn once it is added to a `Ui`"]
pub struct Card<'a> {
    role: Role,
    contents: Box<dyn FnOnce(&mut egui::Ui) + 'a>,
}

impl<'a> Card<'a> {
    pub fn new(role: Role, contents: impl FnOnce(&mut egui::Ui) + 'a) -> Self {
        Self {
            role,
            contents: Box::new(contents),
        }
    }
}

impl egui::Widget for Card<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let Self { role, contents } = self;
        egui::Frame::new()
            .fill(role.tint())
            .corner_radius(ROUNDING)
            .inner_margin(padding::CARD)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing = egui::Vec2::splat(space::MEDIUM);
                contents(ui);
            })
            .response
    }
}

/// What a card that can be picked shows above its name.
#[derive(Clone, Copy)]
pub enum Art {
    Icon(Icon),
    /// A square picture, which fills the width of the card.
    Picture(egui::TextureId),
}

/// A card of `size` to pick, with `art` above its `name`:
/// `ui.add(ChoiceCard::new(size, Art::Icon(icon), "Open an object"))`.
///
/// While the pointer is over it, or the keyboard has picked it, it has the colour of what the user
/// most likely wants.
#[must_use = "it is only drawn once it is added to a `Ui`"]
pub struct ChoiceCard<'a> {
    size: egui::Vec2,
    art: Art,
    name: &'a str,
}

impl<'a> ChoiceCard<'a> {
    pub fn new(size: egui::Vec2, art: Art, name: &'a str) -> Self {
        Self { size, art, name }
    }

    /// Where the card draws its art, relative to the card's top-left corner.
    pub fn art_rect(&self, style: &egui::Style) -> egui::Rect {
        let name_font = egui::TextStyle::Button.resolve(style);
        let art_size = match self.art {
            Art::Icon(_) => HUGE_ICON_SIZE,
            Art::Picture(_) => self.size.x - 2.0 * space::SMALL,
        };
        let top = (self.size.y - (art_size + space::MEDIUM + name_font.size)) / 2.0;
        let left = (self.size.x - art_size) / 2.0;
        egui::Rect::from_min_size(egui::pos2(left, top), egui::Vec2::splat(art_size))
    }
}

impl egui::Widget for ChoiceCard<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let place = self.art_rect(ui.style());
        let Self { size, art, name } = self;
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
        let is_picked = response.hovered() || response.has_focus();
        let role = if is_picked { PRIMARY } else { SECONDARY };
        let painter = ui.painter();
        painter.rect_filled(rect, ROUNDING, role.fill);
        let name_font = egui::TextStyle::Button.resolve(ui.style());
        let place = place.translate(rect.min.to_vec2());
        match art {
            Art::Icon(icon) => {
                _ = painter.text(
                    place.center(),
                    egui::Align2::CENTER_CENTER,
                    icon.glyph(),
                    egui::FontId::proportional(place.width()),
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
}
