//! The palette: every colour that the window uses, named for what it means.

use bevy_egui::egui::Color32;

/// The colours of one meaning. Text on a filled background always has the colour that goes with
/// that background, so that it can be read.
#[derive(Clone, Copy, Debug)]
pub struct Role {
    /// For text and icons on a panel.
    pub color: Color32,
    /// For the background of what is filled, such as a button.
    pub fill: Color32,
    /// For text and icons on `fill`.
    pub on_fill: Color32,
}

impl Role {
    /// The faint background of a box or a row that is about this, for ordinary text.
    pub fn tint(&self) -> Color32 {
        self.color.gamma_multiply(0.08)
    }

    /// A quieter `fill`, for what should stand out less than a filled button or a selected row.
    pub fn soft_fill(&self) -> Color32 {
        self.fill.gamma_multiply(0.45)
    }
}

/// What the user most likely wants to do, and what is selected.
pub const PRIMARY: Role = Role {
    color: Color32::from_rgb(192, 222, 255),
    fill: Color32::from_rgb(0, 92, 128),
    on_fill: Color32::from_rgb(192, 222, 255),
};
/// Other choices, such as ordinary buttons.
pub const SECONDARY: Role = Role {
    color: Color32::from_gray(180),
    fill: Color32::from_gray(60),
    on_fill: Color32::from_gray(180),
};
/// What helps the user to find their way, such as headings, links and examples.
pub const INFO: Role = Role {
    color: Color32::from_rgb(90, 170, 255),
    fill: Color32::from_rgb(25, 80, 140),
    on_fill: Color32::from_rgb(215, 232, 255),
};
/// Something has been done.
pub const SUCCESS: Role = Role {
    color: Color32::from_rgb(110, 200, 130),
    fill: Color32::from_rgb(35, 100, 55),
    on_fill: Color32::from_rgb(215, 245, 222),
};
/// Something may be wrong, or needs the user's attention.
pub const WARNING: Role = Role {
    color: Color32::from_rgb(240, 165, 65),
    fill: Color32::from_rgb(120, 76, 12),
    on_fill: Color32::from_rgb(255, 232, 200),
};
/// Something failed, or will lose something.
pub const ERROR: Role = Role {
    color: Color32::from_rgb(240, 120, 105),
    fill: Color32::from_rgb(140, 45, 38),
    on_fill: Color32::from_rgb(255, 222, 216),
};

/// Text on a panel: ordinary text, titles and what is marked, and explanations.
pub mod text {
    use super::Color32;

    pub const PLAIN: Color32 = Color32::from_gray(140);
    pub const STRONG: Color32 = Color32::WHITE;
    pub const QUIET: Color32 = Color32::from_gray(150);
    /// Around text that is written over the 3D view.
    pub const OUTLINE: Color32 = Color32::from_black_alpha(200);
}

/// What lies behind everything else.
pub mod surface {
    use super::Color32;

    /// Panels and dialogs.
    pub const PANEL: Color32 = Color32::from_gray(27);
    /// What is typed in or copied from, such as a text field or code.
    pub const SUNKEN: Color32 = Color32::from_gray(10);
    /// The lines around dialogs and between parts of a panel.
    pub const BORDER: Color32 = Color32::from_gray(60);
    /// Behind text that is on top of the 3D view.
    pub const LABEL: Color32 = Color32::from_black_alpha(180);
}

/// A control while the pointer is over it, and while it is pressed.
pub const HOVERED: Role = Role {
    color: Color32::from_gray(240),
    fill: Color32::from_gray(70),
    on_fill: Color32::from_gray(240),
};
pub const PRESSED: Role = Role {
    color: Color32::WHITE,
    fill: Color32::from_gray(55),
    on_fill: Color32::WHITE,
};

/// The model's axes.
pub mod axis {
    use super::Color32;

    pub const X: Color32 = Color32::from_rgb(225, 80, 80);
    pub const Y: Color32 = Color32::from_rgb(110, 190, 90);
    pub const Z: Color32 = Color32::from_rgb(90, 140, 240);
}

/// The colours of scripts.
pub mod script {
    use super::Color32;

    pub const COMMENT: Color32 = Color32::from_rgb(130, 130, 130);
    pub const KEYWORD: Color32 = Color32::from_rgb(198, 120, 221);
    pub const TYPE: Color32 = Color32::from_rgb(86, 182, 194);
    pub const NUMBER: Color32 = Color32::from_rgb(209, 154, 102);
    pub const ATTRIBUTE: Color32 = Color32::from_rgb(229, 192, 123);
}

#[cfg(test)]
mod tests {
    use bevy_egui::egui::Rgba;

    use super::*;

    /// How much lighter one of the colours is than the other, as the accessibility guidelines
    /// for the web (WCAG) measure it. They ask for at least 4.5 for text.
    fn contrast(one: Color32, other: Color32) -> f32 {
        let [one, other] = [one, other].map(|color| {
            let color = Rgba::from(color);
            0.2126 * color.r() + 0.7152 * color.g() + 0.0722 * color.b() + 0.05
        });
        one.max(other) / one.min(other)
    }

    #[test]
    fn all_text_can_be_read_on_its_background() {
        let roles = [
            ("primary", PRIMARY),
            ("secondary", SECONDARY),
            ("info", INFO),
            ("success", SUCCESS),
            ("warning", WARNING),
            ("error", ERROR),
            ("hovered", HOVERED),
            ("pressed", PRESSED),
        ];
        for (name, role) in roles {
            let filled = contrast(role.on_fill, role.fill);
            assert!(filled >= 4.5, "{name} on its fill: {filled}");
            let alone = contrast(role.color, surface::PANEL);
            assert!(alone >= 4.5, "{name} on a panel: {alone}");
        }
        let soft = surface::PANEL.blend(PRIMARY.soft_fill());
        for (name, color) in [
            ("selected", PRIMARY.on_fill),
            ("ordinary", SECONDARY.on_fill),
            ("failed", ERROR.color),
        ] {
            let contrast = contrast(color, soft);
            assert!(contrast >= 4.5, "{name} on the soft fill: {contrast}");
        }
        for (name, color) in [("plain", text::PLAIN), ("quiet", text::QUIET)] {
            let contrast = contrast(color, surface::PANEL);
            assert!(contrast >= 4.5, "{name} text: {contrast}");
        }
        let code = [
            ("comment", script::COMMENT),
            ("keyword", script::KEYWORD),
            ("type", script::TYPE),
            ("number", script::NUMBER),
            ("attribute", script::ATTRIBUTE),
        ];
        for (name, color) in code {
            let contrast = contrast(color, surface::SUNKEN);
            assert!(contrast >= 4.5, "{name} in a script: {contrast}");
        }
    }
}
