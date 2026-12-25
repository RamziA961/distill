//! What is written over the 3D view: the key at its bottom, with a legend for each thing
//! shown and the model's size and volume, and whether the model is still being worked out.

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

/// How long the spinner takes to fade in and out, in seconds: long enough that a change done
/// in a few frames hardly shows it.
const SPINNER_FADE: f32 = 0.3;

/// How wide the spinner is, in logical pixels.
const SPINNER_SIZE: f32 = 22.0;

/// Draws the key centred at the bottom of `view`, the part of the window the 3D view
/// covers: a legend for each thing shown that has one, or nothing.
pub(super) fn draw_legends(ctx: &egui::Context, view: egui::Rect, shown: &Shown) {
    let Shown {
        preview,
        section,
        thin,
        totals,
        ..
    } = shown;
    let step_count = **preview == PreviewView::StepCount;
    let sign = **preview == PreviewView::Sign;
    let thin_walls = (**preview == PreviewView::ThinWalls)
        .then_some(thin.threshold)
        .flatten();
    if !step_count && !sign && thin_walls.is_none() && !section.enabled && totals.totals.is_none() {
        return;
    }
    egui::Area::new(egui::Id::new("legends"))
        .pivot(egui::Align2::CENTER_BOTTOM)
        .fixed_pos(egui::pos2(view.center().x, view.bottom() - MARGIN))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::window(ui.style()).show(ui, |ui| {
                if step_count {
                    step_count_legend(ui);
                }
                if sign {
                    sign_legend(ui);
                }
                if let Some(threshold) = thin_walls {
                    thin_walls_legend(ui, threshold);
                }
                if section.enabled {
                    section_legend(ui);
                }
                totals_legend(ui, totals);
            });
        });
}

/// Says in the middle of `view` that the object has nothing in it yet, and what to do.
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

/// Turns a spinner in the bottom right corner of `view` while the model is `settling`: what
/// is drawn may then still be the model as it was before the last change.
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

/// Three quarters of a circle, turning once a second. egui's own shrinks to a dot as it turns.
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

/// The model's size and volume, in model units: the size's three numbers to the decimals
/// that give the largest four significant figures. The numbers are dimmed while they are
/// worked out again.
fn totals_legend(ui: &mut egui::Ui, totals: &ModelTotals) {
    let Some(found) = totals.totals else {
        return;
    };
    let across = |sides: &[f32]| {
        let places = decimals(sides.iter().copied().fold(0.0, f32::max));
        let sides = sides.iter().map(|side| format!("{side:.places$}"));
        sides.collect::<Vec<_>>().join(" × ")
    };
    let value = |text: String| {
        let text = egui::RichText::new(text);
        if totals.updating { text.weak() } else { text }
    };
    egui::Grid::new("model totals")
        .num_columns(2)
        .spacing(egui::vec2(12.0, 2.0))
        .show(ui, |ui| {
            ui.weak("Size");
            ui.label(value(match found.size {
                Some(size) => across(&size.to_array()),
                None => "no solid".to_string(),
            }));
            ui.end_row();
            ui.weak("Volume");
            ui.label(value(number(found.volume)));
            ui.end_row();
            if let Some(section) = totals.section {
                ui.weak("Section");
                ui.label(across(&section.to_array()));
                ui.end_row();
            }
        });
}

/// The section plane's colours, with the spacing of its lines.
fn section_legend(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        for (color, name) in [
            (SECTION_INSIDE_COLOR, "inside"),
            (SECTION_OUTSIDE_COLOR, "outside"),
        ] {
            swatch(ui, color);
            ui.small(name);
        }
        ui.small(format!(
            "· a line every {SECTION_CONTOUR_VOXELS} voxels, white on the surface"
        ));
    });
}

/// The step-count ramp, from blue to red, with its scale.
fn step_count_legend(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.small("0");
        // The shader's: blue, through green, to red.
        ramp(ui, |h| [h, 4.0 * h * (1.0 - h), 1.0 - h]);
        ui.small(format!("{STEP_COUNT_SCALE}+ samples"));
    });
}

/// The sign view's ramp, from a little inside the solid to a lot, and its colour for a sign
/// error.
fn sign_legend(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.small("inside: 0");
        let voxels = 3.0 * SIGN_SCALE_VOXELS;
        ramp(ui, |along| {
            let h = 1.0 - (-along * voxels / SIGN_SCALE_VOXELS).exp();
            let [a, b] = [SIGN_THIN_COLOR, SIGN_THICK_COLOR];
            [0, 1, 2].map(|c| a[c] + (b[c] - a[c]) * h)
        });
        ui.small(format!("{voxels} voxels"));
        swatch(ui, SIGN_EDGE_COLOR);
        ui.small("inside at the grid's edge: a sign error");
    });
}

/// The thin-wall ramp, from red for the thinnest to yellow near the threshold.
fn thin_walls_legend(ui: &mut egui::Ui, threshold: f32) {
    ui.horizontal(|ui| {
        ui.small("0");
        ramp(ui, |h| [1.0, 0.85 * h, 0.0]);
        ui.small(number(threshold));
        ui.weak(egui::RichText::new("· walls under this are marked").small());
    });
}

/// A small square of `color`.
fn swatch(ui: &mut egui::Ui, color: [f32; 3]) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, rgb(color));
}

/// A strip of `color` at 0 to 1 along it.
fn ramp(ui: &mut egui::Ui, color: impl Fn(f32) -> [f32; 3]) {
    const PARTS: u32 = 24;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(96.0, 8.0), egui::Sense::hover());
    let width = rect.width() / PARTS as f32;
    for i in 0..PARTS {
        let left = rect.left() + width * i as f32;
        // A little over the next part, so no gap shows between them.
        let part = egui::Rect::from_min_max(
            egui::pos2(left, rect.top()),
            egui::pos2(left + width + 0.5, rect.bottom()),
        );
        let along = (i as f32 + 0.5) / PARTS as f32;
        ui.painter().rect_filled(part, 0.0, rgb(color(along)));
    }
}

fn rgb([r, g, b]: [f32; 3]) -> egui::Color32 {
    egui::Rgba::from_rgb(r, g, b).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The spinner fades in while the model settles, inside the view, and leaves nothing
    /// drawn once it has.
    #[test]
    fn the_spinner_turns_only_while_the_model_settles() {
        let ctx = egui::Context::default();
        let view = egui::Rect::from_min_size(egui::pos2(100.0, 0.0), egui::vec2(400.0, 300.0));
        let mut seconds = 0.0;
        // Past the fade, a tenth of a second a frame.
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
