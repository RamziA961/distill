//! The look of the window: its colours in `palette`, its text sizes and spacing here, and in
//! `parts` the pieces that panels and dialogs are built from. Everything that the window draws
//! takes its look from here, so that it is the same everywhere and can be changed in one place.
//!
//! [`apply`] gives the look to egui too, whose own buttons and fields then match. The colours in
//! which the 3D view draws the model are not here, because the GPU draws those.

mod button;
mod card;
mod divider;
mod icon;
mod meter;
mod palette;
mod parts;
mod setting;
mod step_slider;

use bevy_egui::egui::{self, FontFamily, FontId, Stroke, TextStyle, style::WidgetVisuals};

pub use button::Button;
pub use card::{Art, Card, ChoiceCard};
pub use divider::Divider;
pub use icon::{Icon, style_windows};
pub use meter::Meter;
pub use palette::{
    ERROR, HOVERED, INFO, PRESSED, PRIMARY, Role, SECONDARY, SUCCESS, WARNING, axis, script,
    surface, text,
};
pub use parts::{Tone, code_box, message, messages, over_view, picture, quiet, spaced, tab, title};
pub use setting::Setting;
pub use step_slider::StepSlider;

/// The size of titles, in logical pixels. Other text has the sizes of egui.
pub const TITLE_SIZE: f32 = 15.0;
/// The size of icons that stand alone, and of the largest ones, which have a name below them.
pub const ICON_SIZE: f32 = 18.0;
pub const LARGE_ICON_SIZE: f32 = 24.0;
/// The size of the icon on a card that fills much of a dialog.
pub const HUGE_ICON_SIZE: f32 = 40.0;

/// The space between things, in logical pixels. Use these for any space that has no reason to
/// have another size.
pub mod space {
    /// Between things that belong together, such as a picture and its name.
    pub const SMALL: f32 = 4.0;
    /// Between one thing and the next.
    pub const MEDIUM: f32 = 8.0;
    /// Between the parts of a panel.
    pub const LARGE: f32 = 12.0;
    /// Between sections.
    pub const HUGE: f32 = 16.0;
}

/// The space between the edge of something and its content, in logical pixels.
pub mod padding {
    use super::{egui::Vec2, space};

    pub const DIALOG: f32 = space::HUGE;
    pub const PANEL: f32 = space::LARGE;
    pub const CARD: f32 = space::LARGE;
    /// A message, a notice or code.
    pub const BOX: f32 = space::MEDIUM;
    /// A field to search in.
    pub const FIELD: Vec2 = Vec2::new(8.0, 6.0);
    /// A small button inside a panel.
    pub const BUTTON: Vec2 = Vec2::new(4.0, 1.0);
    /// A short label drawn over something else, such as a card's picture.
    pub const TAG: Vec2 = Vec2::new(6.0, 2.0);
}

/// How round the corners of everything that has a background are, in logical pixels.
pub const ROUNDING: f32 = 6.0;
/// The height of a row that can be picked, such as a tab, and of a button that ends a dialog.
pub const ROW_HEIGHT: f32 = 28.0;
pub const BUTTON_HEIGHT: f32 = 32.0;

/// Gives egui the look for everything that it draws by itself. There is only a dark look, so
/// this does not follow the system.
pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        let title = FontId::new(TITLE_SIZE, FontFamily::Proportional);
        style.text_styles.insert(TextStyle::Heading, title);
        style.spacing.button_padding = padding::BUTTON;

        let visuals = &mut style.visuals;
        visuals.error_fg_color = ERROR.color;
        visuals.warn_fg_color = WARNING.color;
        visuals.hyperlink_color = INFO.color;
        visuals.panel_fill = surface::PANEL;
        visuals.window_fill = surface::PANEL;
        visuals.window_stroke.color = surface::BORDER;
        visuals.extreme_bg_color = surface::SUNKEN;
        visuals.selection.bg_fill = PRIMARY.fill;
        visuals.selection.stroke.color = PRIMARY.on_fill;

        let widgets = &mut visuals.widgets;
        widgets.noninteractive.fg_stroke.color = text::PLAIN;
        widgets.noninteractive.bg_stroke.color = surface::BORDER;
        fill(&mut widgets.inactive, SECONDARY);
        fill(&mut widgets.hovered, HOVERED);
        fill(&mut widgets.active, PRESSED);
    });
}

/// Fills the controls that look like `widget` with the colours of `role`.
fn fill(widget: &mut WidgetVisuals, role: Role) {
    widget.bg_fill = role.fill;
    widget.weak_bg_fill = role.fill;
    widget.fg_stroke = Stroke::new(widget.fg_stroke.width, role.on_fill);
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    /// The Rust files in `folder` and in the folders inside it.
    fn sources(folder: &Path) -> Vec<PathBuf> {
        let entries = fs::read_dir(folder).unwrap();
        let paths = entries.map(|entry| entry.unwrap().path());
        paths
            .flat_map(|path| match path.is_dir() {
                true => sources(&path),
                false => vec![path],
            })
            .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
            .collect()
    }

    /// A colour, a text size, a rounding or a padding that is written somewhere else would not change with
    /// the rest.
    #[test]
    fn the_look_is_only_decided_here() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let own = src.join("ui/theme");
        let digit = |after: &str| after.starts_with(|first: char| first.is_ascii_digit());
        let mut found = Vec::new();
        for path in sources(&src)
            .iter()
            .filter(|path| !path.starts_with(&own) && **path != own.with_extension("rs"))
        {
            for (number, line) in fs::read_to_string(path).unwrap().lines().enumerate() {
                let made = line.contains("Color32::from_");
                let sized = [
                    "corner_radius(",
                    ".size(",
                    "FontId::proportional(",
                    "margin(",
                    "add_space(",
                ]
                .iter()
                .any(|call| line.split(call).skip(1).any(digit));
                if made || sized {
                    let line = line.trim();
                    found.push(format!("{}:{}: {line}", path.display(), number + 1));
                }
            }
        }
        assert!(found.is_empty(), "use `theme` for:\n{}", found.join("\n"));
    }
}
