//! The key at the bottom of the 3D view: a legend for each thing shown, and the model's
//! size and volume.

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
