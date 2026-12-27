//! The look of the window: its colours, text sizes and spacing, and in `parts` the pieces that
//! panels and dialogs are built from. Everything that the window draws takes its look from here,
//! so that it is the same everywhere and can be changed in one place.
//!
//! Colours are named for what they mean, not for how they look. [`apply`] also gives them to
//! egui, whose own buttons and fields then match. The colours in which the 3D view draws the
//! model are not here, because the GPU draws those.

mod parts;

use bevy_egui::egui::{self, Color32, FontFamily, FontId, TextStyle};

pub use parts::{
    Tone, button, card, code_box, losing_button, main_button, message, messages, quiet, spaced,
    tab, title, wide_button,
};

/// Something failed, or will lose something.
pub const ERROR: Color32 = Color32::from_rgb(240, 120, 105);
/// Something may be wrong, or needs the user's attention.
pub const WARNING: Color32 = Color32::from_rgb(240, 165, 65);
/// Something has been done.
pub const DONE: Color32 = Color32::from_rgb(110, 200, 130);
/// What stands out in a list: its headings, and what is open or under the pointer.
pub const ACCENT: Color32 = Color32::from_rgb(90, 170, 255);
/// Explanations. They are quieter than other text, but still easy to read.
pub const QUIET: Color32 = Color32::from_gray(150);
/// Text on top of the 3D view, and what is behind it.
pub const OVER_VIEW: Color32 = Color32::WHITE;
pub const BEHIND_TEXT: Color32 = Color32::from_black_alpha(180);

/// The model's axes.
pub const X_AXIS: Color32 = Color32::from_rgb(225, 80, 80);
pub const Y_AXIS: Color32 = Color32::from_rgb(110, 190, 90);
pub const Z_AXIS: Color32 = Color32::from_rgb(90, 140, 240);

/// The colours of scripts.
pub mod script {
    use super::Color32;

    pub const COMMENT: Color32 = Color32::from_rgb(130, 130, 130);
    pub const KEYWORD: Color32 = Color32::from_rgb(198, 120, 221);
    pub const TYPE: Color32 = Color32::from_rgb(86, 182, 194);
    pub const NUMBER: Color32 = Color32::from_rgb(209, 154, 102);
    pub const ATTRIBUTE: Color32 = Color32::from_rgb(229, 192, 123);
}

/// How strongly a colour tints the background of what it marks.
pub const TINT: f32 = 0.08;

/// The size of titles, in logical pixels. Other text has the sizes of egui.
pub const TITLE_SIZE: f32 = 15.0;
/// The size of icons that stand alone, and of the largest ones, which have a name below them.
pub const ICON_SIZE: f32 = 18.0;
pub const LARGE_ICON_SIZE: f32 = 24.0;

/// The space between things and around them, in logical pixels. Use these for any space that has
/// no reason to have another size.
pub mod space {
    /// Between things that belong together, such as a picture and its name.
    pub const SMALL: f32 = 4.0;
    /// Between one thing and the next.
    pub const MEDIUM: f32 = 8.0;
    /// Around the content of a panel, and between its parts.
    pub const LARGE: f32 = 12.0;
    /// Around the content of a dialog, and between sections.
    pub const HUGE: f32 = 16.0;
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
        style.visuals.error_fg_color = ERROR;
        style.visuals.warn_fg_color = WARNING;
        style.visuals.hyperlink_color = ACCENT;
        let title = FontId::new(TITLE_SIZE, FontFamily::Proportional);
        style.text_styles.insert(TextStyle::Heading, title);
    });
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

    /// A colour, a text size or a rounding that is written somewhere else would not change with
    /// the rest.
    #[test]
    fn the_look_is_only_decided_here() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let own = [src.join("theme.rs"), src.join("theme/parts.rs")];
        let digit = |after: &str| after.starts_with(|first: char| first.is_ascii_digit());
        let mut found = Vec::new();
        for path in sources(&src).iter().filter(|path| !own.contains(path)) {
            for (number, line) in fs::read_to_string(path).unwrap().lines().enumerate() {
                let made = line.contains("Color32::from_");
                let sized = ["corner_radius(", ".size(", "FontId::proportional("]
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
