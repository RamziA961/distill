//! What is written over the 3D view. In the corner, there is a key with the colours of the view
//! mode and the model's size and volume.

use bevy::prelude::*;
use bevy_egui::egui;
use distill_bevy::{
    PreviewView, SECTION_CONTOUR_VOXELS, SECTION_INSIDE_COLOR, SECTION_OUTSIDE_COLOR,
    SIGN_EDGE_COLOR, SIGN_SCALE_VOXELS, SIGN_THICK_COLOR, SIGN_THIN_COLOR, STEP_COUNT_SCALE,
};

use super::toolbar::{MARGIN, Shown};
use crate::{lengths::Lengths, measure::ModelTotals, ui::warning_list, warnings::Warning};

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
                warning_list::list(ui, warnings);
            });
            match *shown.preview {
                // The mesh has its own colour.
                _ if shown.source.on => {}
                PreviewView::Shaded => {}
                PreviewView::StepCount => step_count_legend(ui),
                PreviewView::Sign => sign_legend(ui),
                PreviewView::ThinWalls => {
                    if let Some(threshold) = shown.thin.threshold {
                        thin_walls_legend(ui, threshold, shown.lengths());
                    }
                }
            }
            totals_legend(ui, &shown.totals, shown.lengths());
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

/// Shows the model's size and volume, in the unit of `lengths`, and the size of the solid where
/// the section cuts it. The numbers are dimmed while they are being computed again.
fn totals_legend(ui: &mut egui::Ui, totals: &ModelTotals, lengths: Lengths) {
    let Some(found) = totals.totals else {
        return;
    };
    let unit = lengths.unit();
    let mut line = |text: String, hint: &str| {
        let text = egui::RichText::new(text);
        let text = if totals.updating { text.weak() } else { text };
        let label = egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend);
        ui.add(label.selectable(false)).on_hover_text(hint);
    };
    if let Some(section) = totals.section {
        let hint = format!("The size of the solid the section cuts, in {unit}");
        line(
            format!("section {}", lengths.sides(&section.to_array())),
            &hint,
        );
    }
    let size = match found.bounds {
        Some(bounds) => lengths.sides(&bounds.extent().to_array()),
        None => "no solid".to_string(),
    };
    let volume = lengths.volume(found.volume);
    line(
        format!("{size}  ·  volume {volume}"),
        &format!("The model's size along X, Y and Z, and its volume, in {unit}"),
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
fn thin_walls_legend(ui: &mut egui::Ui, threshold: f32, lengths: Lengths) {
    let hint = "Walls thinner than this are marked, red where thinnest";
    ui.horizontal(|ui| {
        scale(ui, "0", lengths.text(threshold), hint, |h| {
            [1.0, 0.85 * h, 0.0]
        });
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
