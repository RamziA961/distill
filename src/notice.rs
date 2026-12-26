//! Notices: a line in the top left corner of the 3D view, faint and coloured for what it is
//! about, of something that needs no answer. Each goes by itself after a while, or once it is clicked.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};

use crate::{dialog::ROUNDING, editor::Icon};

/// The widest one is, in logical pixels: longer text is cut short.
const WIDEST: f32 = 360.0;
const PADDING: i8 = 10;
/// The space around them all.
const MARGIN: f32 = 8.0;
/// How much of its colour is in what it is written on.
const TINT: f32 = 0.25;
/// How solid one is until it is hovered over.
const FAINT: f32 = 0.8;
/// How long it takes to fade away, in seconds, at the end of its time.
const FADE: f32 = 0.6;
/// The most of its time one frame uses up, in seconds: writing holds frames up in a browser.
const LONGEST_FRAME: f32 = 0.1;
const GAP: f32 = 6.0;

pub struct NoticePlugin;

impl Plugin for NoticePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Notices>()
            .add_systems(EguiPrimaryContextPass, draw);
    }
}

/// The notices shown, the newest last.
#[derive(Resource, Default)]
pub struct Notices(Vec<Notice>);

pub struct Notice {
    /// What it is about: there is one at a time about each thing.
    pub about: &'static str,
    pub kind: Kind,
    pub text: String,
    /// More of it, shown when it is hovered over.
    pub more: String,
    /// How long it is shown for, in seconds.
    pub seconds: f32,
}

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// Something was done.
    Done,
    /// There is something the user may want to do.
    Reminder,
}

impl Kind {
    fn look(self) -> (Icon, egui::Color32) {
        match self {
            Self::Done => (Icon::Done, egui::Color32::from_rgb(110, 200, 130)),
            Self::Reminder => (Icon::History, egui::Color32::from_rgb(240, 180, 80)),
        }
    }
}

impl Notices {
    /// Shows `notice`, in place of any about the same thing.
    pub fn show(&mut self, notice: Notice) {
        self.dismiss(notice.about);
        self.0.push(notice);
    }

    /// Takes away the notice about this, if there is one.
    pub fn dismiss(&mut self, about: &str) {
        self.0.retain(|notice| notice.about != about);
    }
}

fn place_id() -> egui::Id {
    egui::Id::new("notices")
}

/// Has the notices shown at the top left of `view`, the part of the window the 3D view covers,
/// or below the `toolbar` if that is in the way.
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
        // It waits while it is read.
        if !area.response.contains_pointer() {
            notice.seconds -= passed;
        }
        !area.inner && notice.seconds > 0.0
    });
    Ok(())
}

/// Draws `notice`, and gives whether it was clicked.
fn draw_one(ui: &mut egui::Ui, id: egui::Id, notice: &Notice) -> bool {
    let place = ui.ctx().memory(|memory| memory.area_rect(id));
    let hovered = place.is_some_and(|place| ui.rect_contains_pointer(place));
    let solid = ui.ctx().animate_bool(id.with("hovered"), hovered);
    let left = (notice.seconds / FADE).clamp(0.0, 1.0);
    ui.multiply_opacity(egui::lerp(FAINT..=1.0, solid) * left);
    let (icon, color) = notice.kind.look();
    let fill = ui.visuals().window_fill.lerp_to_gamma(color, TINT);
    let shown = egui::Frame::new()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.5)))
        .corner_radius(ROUNDING)
        .inner_margin(egui::Margin::symmetric(PADDING, 6))
        .show(ui, |ui| {
            ui.set_max_width(WIDEST - 2.0 * f32::from(PADDING));
            ui.horizontal(|ui| {
                ui.colored_label(color, icon.glyph());
                let text =
                    egui::RichText::new(&notice.text).color(ui.visuals().strong_text_color());
                ui.add(egui::Label::new(text).selectable(false).truncate());
            });
        });
    let whole = shown.response.interact(egui::Sense::click());
    let clicked = whole.clicked();
    whole.on_hover_text(&notice.more);
    clicked
}
