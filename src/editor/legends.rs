//! What is written over the 3D view. In the corner, there is a key with the colours of the view
//! mode and the model's size and volume. A spinner shows whether the model is still being
//! computed.

use bevy::prelude::*;
use bevy_egui::egui;
use distill_bevy::{
    PreviewView, SECTION_CONTOUR_VOXELS, SECTION_INSIDE_COLOR, SECTION_OUTSIDE_COLOR,
    SIGN_EDGE_COLOR, SIGN_SCALE_VOXELS, SIGN_THICK_COLOR, SIGN_THIN_COLOR, STEP_COUNT_SCALE,
};

use super::{
    measure::{ModelTotals, decimals, number},
    toolbar::{MARGIN, Shown},
};
use crate::warnings::{self, Warning};

/// How long the spinner takes to fade in and out, in seconds. This is long enough for the
/// spinner to be barely visible during a change that only takes a few frames.
const SPINNER_FADE: f32 = 0.3;

/// The width of the spinner, in logical pixels.
const SPINNER_SIZE: f32 = 22.0;

/// Draws the key at the bottom left of `view`, the part of the window that the 3D view covers.
/// From top to bottom, it has the `warnings` about the model, the colours of the view mode if it
/// has a colour scale, and the model's size and volume.
pub(super) fn draw_legends(
    ctx: &egui::Context,
    view: egui::Rect,
    shown: &Shown,
    warnings: &[Warning],
) {
    egui::Area::new(egui::Id::new("legends"))
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(view.left_bottom() + egui::vec2(2.0 * MARGIN, -MARGIN))
        .show(ctx, |ui| {
            ui.scope(|ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                warnings::list(ui, warnings);
            });
            match *shown.preview {
                // The mesh has its own colour.
                _ if shown.source.on => {}
                PreviewView::Shaded => {}
                PreviewView::StepCount => step_count_legend(ui),
                PreviewView::Sign => sign_legend(ui),
                PreviewView::ThinWalls => {
                    if let Some(threshold) = shown.thin.threshold {
                        thin_walls_legend(ui, threshold);
                    }
                }
            }
            totals_legend(ui, &shown.totals);
        });
}

/// Says in the middle of `view` that the object is still empty, and what to do.
pub(super) fn draw_empty(ctx: &egui::Context, view: egui::Rect) {
    egui::Area::new(egui::Id::new("nothing yet"))
        .pivot(egui::Align2::CENTER_CENTER)
        .fixed_pos(view.center())
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::window(ui.style()).show(ui, |ui| {
                ui.label("Nothing here yet. Add a step that makes a shape.");
            });
        });
}

/// Shows a spinner in the bottom right corner of `view` while the model is `settling`. What is
/// drawn may then still be the model from before the last change.
pub(super) fn draw_spinner(ctx: &egui::Context, view: egui::Rect, settling: bool) {
    let id = egui::Id::new("settling");
    let opacity = ctx.animate_bool_with_time(id, settling, SPINNER_FADE);
    if opacity == 0.0 {
        return;
    }
    egui::Area::new(id)
        .pivot(egui::Align2::RIGHT_BOTTOM)
        .fixed_pos(view.right_bottom() - egui::Vec2::splat(2.0 * MARGIN))
        .interactable(false)
        .show(ctx, |ui| {
            ui.multiply_opacity(opacity);
            spinner(ui);
        });
}

/// Three quarters of a circle that turn once per second. egui's own spinner shrinks to a dot as
/// it turns.
fn spinner(ui: &mut egui::Ui) {
    const POINTS: usize = 32;
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(SPINNER_SIZE), egui::Sense::hover());
    let stroke = egui::Stroke::new(2.5, ui.visuals().text_color());
    let radius = (SPINNER_SIZE - stroke.width) / 2.0;
    let turned = ui.input(|input| input.time).fract() as f32;
    let arc = (0..=POINTS).map(|point| {
        let along = 0.75 * point as f32 / POINTS as f32;
        let angle = (turned + along) * std::f32::consts::TAU;
        rect.center() + radius * egui::Vec2::angled(angle)
    });
    ui.painter().line(arc.collect(), stroke);
    ui.ctx().request_repaint();
}

/// Shows the model's size and volume, in model units, and the size of the solid where the
/// section cuts it. All numbers of a size have as many decimals as give the largest one four
/// significant figures. The numbers are dimmed while they are being computed again.
fn totals_legend(ui: &mut egui::Ui, totals: &ModelTotals) {
    let Some(found) = totals.totals else {
        return;
    };
    let across = |sides: &[f32]| {
        let places = decimals(sides.iter().copied().fold(0.0, f32::max));
        let sides = sides.iter().map(|side| format!("{side:.places$}"));
        sides.collect::<Vec<_>>().join(" × ")
    };
    let mut line = |text: String, hint: &str| {
        let text = egui::RichText::new(text);
        let text = if totals.updating { text.weak() } else { text };
        let label = egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend);
        ui.add(label.selectable(false)).on_hover_text(hint);
    };
    if let Some(section) = totals.section {
        let hint = "The size of the solid the section cuts, in model units";
        line(format!("section {}", across(&section.to_array())), hint);
    }
    let size = match found.bounds {
        Some(bounds) => across(&bounds.extent().to_array()),
        None => "no solid".to_string(),
    };
    line(
        format!("{size}  ·  volume {}", number(found.volume)),
        "The model's size along X, Y and Z, and its volume, in model units",
    );
}

/// The colours in which the section plane is drawn. Pointing at one shows what it means.
pub(super) fn section_swatches(ui: &mut egui::Ui) {
    for (color, side) in [
        (SECTION_INSIDE_COLOR, "Inside the solid"),
        (SECTION_OUTSIDE_COLOR, "Outside the solid"),
    ] {
        swatch(ui, color).on_hover_text(format!(
            "{side}. A line every {SECTION_CONTOUR_VOXELS} voxels from the surface, which is \
             white."
        ));
    }
}

/// A colour scale from `from` to `to`. Pointing at it shows `hint`.
fn scale(ui: &mut egui::Ui, from: &str, to: String, hint: &str, color: impl Fn(f32) -> [f32; 3]) {
    ui.small(from);
    ramp(ui, color).on_hover_text(hint);
    ui.small(to);
}

/// The colour scale for the step count, from blue to red.
fn step_count_legend(ui: &mut egui::Ui) {
    let hint = "How many times each ray sampled the field: red is costly to draw";
    ui.horizontal(|ui| {
        // These are the same as in the shader: blue, through green, to red.
        let color = |h| [h, 4.0 * h * (1.0 - h), 1.0 - h];
        scale(ui, "0", format!("{STEP_COUNT_SCALE}+ samples"), hint, color);
    });
}

/// The colour scale of the sign view, from a little to a lot inside the solid, and its colour
/// for a wrong sign.
fn sign_legend(ui: &mut egui::Ui) {
    let voxels = 3.0 * SIGN_SCALE_VOXELS;
    let color = |along: f32| {
        let h = 1.0 - (-along * voxels / SIGN_SCALE_VOXELS).exp();
        let [a, b] = [SIGN_THIN_COLOR, SIGN_THICK_COLOR];
        [0, 1, 2].map(|c| a[c] + (b[c] - a[c]) * h)
    };
    let hint = "How much of each ray is inside the solid";
    ui.horizontal(|ui| {
        scale(ui, "0", format!("{voxels} voxels"), hint, color);
        swatch(ui, SIGN_EDGE_COLOR).on_hover_text("Inside at the grid's edge: a sign error");
    });
}

/// The colour scale for thin walls, from red for the thinnest to yellow near the threshold.
fn thin_walls_legend(ui: &mut egui::Ui, threshold: f32) {
    let hint = "Walls thinner than this are marked, red where thinnest";
    ui.horizontal(|ui| {
        scale(ui, "0", number(threshold), hint, |h| [1.0, 0.85 * h, 0.0]);
    });
}

/// A small square of `color`.
fn swatch(ui: &mut egui::Ui, color: [f32; 3]) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, rgb(color));
    response
}

/// A strip with the colours that `color` returns, from 0 to 1 along it.
fn ramp(ui: &mut egui::Ui, color: impl Fn(f32) -> [f32; 3]) -> egui::Response {
    const PARTS: u32 = 24;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(96.0, 8.0), egui::Sense::hover());
    let width = rect.width() / PARTS as f32;
    for i in 0..PARTS {
        let left = rect.left() + width * i as f32;
        // Overlap the next part slightly, so that no gap shows between them.
        let part = egui::Rect::from_min_max(
            egui::pos2(left, rect.top()),
            egui::pos2(left + width + 0.5, rect.bottom()),
        );
        let along = (i as f32 + 0.5) / PARTS as f32;
        ui.painter().rect_filled(part, 0.0, rgb(color(along)));
    }
    response
}

fn rgb([r, g, b]: [f32; 3]) -> egui::Color32 {
    egui::Rgba::from_rgb(r, g, b).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The spinner fades in while the model settles. It is inside the view, and nothing of it is
    /// left once the model has settled.
    #[test]
    fn the_spinner_turns_only_while_the_model_settles() {
        let ctx = egui::Context::default();
        let view = egui::Rect::from_min_size(egui::pos2(100.0, 0.0), egui::vec2(400.0, 300.0));
        let mut seconds = 0.0;
        // Go past the fade, at a tenth of a second per frame.
        let mut drawn = |settling| {
            let mut rects = Vec::new();
            for _ in 0..10 {
                seconds += 0.1;
                let input = egui::RawInput {
                    time: Some(seconds),
                    ..default()
                };
                let mut output = ctx.run_ui(input, |ui| draw_spinner(ui.ctx(), view, settling));
                // Nothing draws the frame, so its font textures are never uploaded.
                output.textures_delta.clear();
                rects = (output.shapes.iter())
                    .map(|shape| shape.shape.visual_bounding_rect())
                    .filter(|rect| rect.is_positive())
                    .collect();
            }
            rects
        };
        assert!(drawn(false).is_empty());
        let turning = drawn(true);
        assert!(!turning.is_empty() && turning.iter().all(|rect| view.contains_rect(*rect)));
        assert!(drawn(false).is_empty());
    }
}
