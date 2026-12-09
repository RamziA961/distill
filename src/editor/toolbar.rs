//! The toolbar centred at the top of the 3D view: how the raymarched preview is shown.
//! Further views, such as a section through the field, join it here.

use bevy::prelude::*;
use bevy_egui::egui;
use distill_bevy::{PreviewView, STEP_COUNT_SCALE};

/// Space between the toolbar and the top of the 3D view, in logical pixels.
const MARGIN: f32 = 8.0;

/// Size of the view modes' icons, in logical pixels.
const ICON_SIZE: f32 = 18.0;

/// The view modes: each one's icon in the dropdown, and its name, shown as a tooltip.
const VIEWS: [(PreviewView, &str, &str); 2] = [
    (PreviewView::Shaded, "☀", "Shaded"),
    (PreviewView::StepCount, "🔥", "Step count"),
];

fn icon(view: PreviewView) -> egui::RichText {
    let icon = VIEWS
        .iter()
        .find(|(mode, ..)| *mode == view)
        .map_or("", |(_, icon, _)| icon);
    egui::RichText::new(icon).size(ICON_SIZE)
}

/// Draws the toolbar centred over `view`, the part of the window the 3D view covers, and
/// switches `preview` when a mode is picked. Greyed out while the cursor flies the camera.
pub(super) fn draw_toolbar(
    ctx: &egui::Context,
    view: egui::Rect,
    disabled: bool,
    preview: &mut ResMut<PreviewView>,
) {
    let mut chosen = **preview;
    egui::Area::new(egui::Id::new("toolbar"))
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(egui::pos2(view.center().x, view.top() + MARGIN))
        .show(ctx, |ui| {
            egui::Frame::window(ui.style()).show(ui, |ui| {
                if disabled {
                    ui.disable();
                }
                // Icons only: the closed dropdown and each mode name themselves in tooltips.
                egui::ComboBox::from_id_salt("view mode")
                    .selected_text(icon(chosen))
                    .width(0.0)
                    .show_ui(ui, |ui| {
                        for (mode, _, name) in VIEWS {
                            ui.selectable_value(&mut chosen, mode, icon(mode))
                                .on_hover_text(name);
                        }
                    })
                    .response
                    .on_hover_text("View mode");
                if chosen == PreviewView::StepCount {
                    legend(ui);
                }
            });
        });
    // Only a change marks it changed, as that rewrites every preview's material.
    if chosen != **preview {
        **preview = chosen;
    }
}

/// The step-count ramp, from blue to red, with its scale.
fn legend(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.small("0");
        let (rect, _) = ui.allocate_exact_size(egui::vec2(96.0, 8.0), egui::Sense::hover());
        let steps = 24;
        for i in 0..steps {
            let h = (i as f32 + 0.5) / steps as f32;
            let left = rect.left() + rect.width() * i as f32 / steps as f32;
            let slice = egui::Rect::from_min_max(
                egui::pos2(left, rect.top()),
                egui::pos2(left + rect.width() / steps as f32 + 0.5, rect.bottom()),
            );
            ui.painter().rect_filled(slice, 0.0, ramp(h));
        }
        ui.small(format!("{STEP_COUNT_SCALE}+ samples"));
    });
}

/// The shader's ramp at `h` from 0 to 1: blue, through green, to red.
fn ramp(h: f32) -> egui::Color32 {
    egui::Rgba::from_rgb(h, 4.0 * h * (1.0 - h), 1.0 - h).into()
}
