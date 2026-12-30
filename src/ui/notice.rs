//! Notices are short messages in the top left corner of the 3D view that do not need an answer.
//! They are partly transparent, and have a colour that depends on what they are about. Each
//! disappears after a while, or when it is clicked.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};

use crate::ui::theme::{Icon, ROUNDING, Tone, WARNING, padding, space, surface, text};

/// The largest width of a notice, in logical pixels. Longer text is cut off.
const WIDEST: f32 = 360.0;
/// The space around all of the notices.
const MARGIN: f32 = space::MEDIUM;
/// How strongly a notice's background is tinted with its colour.
const TINT: f32 = 0.25;
/// How opaque a notice is until the pointer is over it.
const FAINT: f32 = 0.8;
/// How long a notice takes to fade away at the end of its time, in seconds.
const FADE: f32 = 0.6;
/// The most time that a single frame can take off a notice, in seconds. In a browser, writing
/// files delays frames.
const LONGEST_FRAME: f32 = 0.1;
const GAP: f32 = space::SMALL;

/// Draws the notices that other parts of the UI ask for.
pub struct NoticePlugin;

impl Plugin for NoticePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Notices>()
            .add_systems(EguiPrimaryContextPass, draw);
    }
}

/// The notices that are shown, with the newest last.
#[derive(Resource, Default)]
pub struct Notices(Vec<Notice>);

/// A short message to the user, which goes away by itself.
pub struct Notice {
    /// What the notice is about. There is only one notice at a time for each subject.
    pub about: &'static str,
    pub kind: Kind,
    /// What happened, in one line. It is cut off if it is too long.
    pub text: String,
    /// What else the user has to know, below the text. Empty if there is nothing.
    pub caption: String,
    /// More details, shown when the pointer is over the notice.
    pub more: String,
    /// How long the notice is shown, in seconds.
    pub seconds: f32,
}

/// What a notice is about, which gives it its colour and icon.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// Something has been done.
    Done,
    /// Something may be wrong.
    Warning,
    /// There is something that the user may want to do.
    Reminder,
}

impl Kind {
    fn look(self) -> (Icon, egui::Color32) {
        match self {
            Self::Done => (Tone::Done.icon(), Tone::Done.role().color),
            Self::Warning => (Tone::Warning.icon(), Tone::Warning.role().color),
            Self::Reminder => (Icon::History, WARNING.color),
        }
    }
}

impl Notices {
    /// Shows `notice`, and replaces any other about the same subject.
    pub fn show(&mut self, notice: Notice) {
        self.dismiss(notice.about);
        self.0.push(notice);
    }

    /// Removes the notice about this subject, if there is one.
    pub fn dismiss(&mut self, about: &str) {
        self.0.retain(|notice| notice.about != about);
    }
}

fn place_id() -> egui::Id {
    egui::Id::new("notices")
}

/// Places the notices at the top left of `view`, the part of the window that the 3D view covers.
/// If the `toolbar` is in the way, they go below it.
pub fn place(ctx: &egui::Context, view: egui::Rect, toolbar: egui::Rect) {
    let mut corner = view.left_top() + egui::Vec2::splat(MARGIN);
    if corner.x + WIDEST + MARGIN > toolbar.left() {
        corner.y = toolbar.bottom() + MARGIN;
    }
    ctx.data_mut(|data| data.insert_temp(place_id(), corner));
}

fn draw(mut contexts: EguiContexts, mut notices: ResMut<Notices>, time: Res<Time<Real>>) -> Result {
    if notices.0.is_empty() {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?.clone();
    let Some(mut corner) = ctx.data(|data| data.get_temp::<egui::Pos2>(place_id())) else {
        return Ok(());
    };
    let passed = time.delta_secs().min(LONGEST_FRAME);
    notices.0.retain_mut(|notice| {
        let id = place_id().with(notice.about);
        let area = egui::Area::new(id)
            .fixed_pos(corner)
            .show(&ctx, |ui| draw_one(ui, id, notice));
        corner.y = area.response.rect.bottom() + GAP;
        // The time does not run while the user reads the notice.
        if !area.response.contains_pointer() {
            notice.seconds -= passed;
        }
        !area.inner && notice.seconds > 0.0
    });
    Ok(())
}

/// Draws `notice`, and returns whether it was clicked.
fn draw_one(ui: &mut egui::Ui, id: egui::Id, notice: &Notice) -> bool {
    let place = ui.ctx().memory(|memory| memory.area_rect(id));
    let hovered = place.is_some_and(|place| ui.rect_contains_pointer(place));
    let solid = ui.ctx().animate_bool(id.with("hovered"), hovered);
    let left = (notice.seconds / FADE).clamp(0.0, 1.0);
    ui.multiply_opacity(egui::lerp(FAINT..=1.0, solid) * left);
    let (icon, color) = notice.kind.look();
    let fill = surface::PANEL.lerp_to_gamma(color, TINT);
    let shown = egui::Frame::new()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.5)))
        .corner_radius(ROUNDING)
        .inner_margin(padding::BOX)
        .show(ui, |ui| {
            ui.set_max_width(WIDEST - 2.0 * padding::BOX);
            ui.horizontal(|ui| {
                ui.colored_label(color, icon.glyph());
                let text = egui::RichText::new(&notice.text).color(text::STRONG);
                ui.add(egui::Label::new(text).selectable(false).truncate());
            });
            if !notice.caption.is_empty() {
                // The greys of other text are too faint on the tinted background.
                let caption = egui::RichText::new(&notice.caption).color(text::STRONG);
                ui.add(egui::Label::new(caption).selectable(false).wrap());
            }
        });
    let whole = shown.response.interact(egui::Sense::click());
    let clicked = whole.clicked();
    whole.on_hover_text(&notice.more);
    clicked
}
