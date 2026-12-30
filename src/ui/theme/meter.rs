//! A bar that shows how something is divided.

use bevy_egui::egui;

use super::{Role, SECONDARY, space, text};

/// The height of the bar, the gap between its parts, and the rounding of their corners.
const HEIGHT: f32 = 10.0;
const GAP: f32 = 2.0;
const ROUNDING: f32 = 2.0;

/// A bar as wide as the space that it is in, which shows how a whole is divided. Its shares go
/// from left to right, each in the colour of a [`Role`], with their texts below the bar:
/// `ui.add(Meter::new("Memory").share("Used: 1 GB", 0.25, INFO).rest("Free: 3 GB"))`.
#[must_use = "it is only drawn once it is added to a `Ui`"]
pub struct Meter<'a> {
    name: &'a str,
    shares: Vec<Share>,
}

struct Share {
    text: String,
    /// How much of the whole it is, from 0 to 1.
    part: f32,
    color: egui::Color32,
}

impl<'a> Meter<'a> {
    /// `name` is not drawn. It is for programs that read the window aloud.
    pub fn new(name: &'a str) -> Self {
        Self {
            name,
            shares: Vec::new(),
        }
    }

    /// Adds a `part` of the whole, from 0 to 1.
    pub fn share(self, text: &str, part: f32, role: Role) -> Self {
        self.colored(text, part, role.color)
    }

    /// Adds what the other shares leave, which looks empty.
    pub fn rest(self, text: &str) -> Self {
        let left = 1.0 - self.shares.iter().map(|share| share.part).sum::<f32>();
        self.colored(text, left.max(0.0), SECONDARY.fill)
    }

    fn colored(mut self, text: &str, part: f32, color: egui::Color32) -> Self {
        let text = text.to_string();
        self.shares.push(Share { text, part, color });
        self
    }
}

impl egui::Widget for Meter<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let Self { name, shares } = self;
        ui.vertical(|ui| {
            let size = egui::vec2(ui.available_width(), HEIGHT);
            let (bar, response) = ui.allocate_exact_size(size, egui::Sense::hover());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::ProgressIndicator, true, name)
            });
            let mut left = bar.left();
            for share in &shares {
                let right = left + share.part * bar.width();
                // A gap between two parts tells them apart without their colours.
                let is_last = right > bar.right() - GAP;
                let end = if is_last { right } else { right - GAP };
                if end > left {
                    let part = egui::Rect::from_x_y_ranges(left..=end, bar.y_range());
                    ui.painter().rect_filled(part, ROUNDING, share.color);
                }
                left = right;
            }
            ui.horizontal_wrapped(|ui| {
                for share in shares {
                    let (patch, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(HEIGHT), egui::Sense::hover());
                    ui.painter().rect_filled(patch, ROUNDING, share.color);
                    let text = egui::RichText::new(share.text).color(text::QUIET);
                    ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend));
                    ui.add_space(space::SMALL);
                }
            });
            response
        })
        .inner
    }
}
