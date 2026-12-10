//! The toolbar centred at the top of the 3D view, one row of controls: how the raymarched
//! preview is shown, the section through it, the camera's views, and the list of controls. The legends of what is shown are in a
//! key centred at the bottom of the 3D view, so the toolbar keeps its width as views change.

use super::ruler::Ruler;
use crate::keymap::Action;
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use distill_bevy::{
    PreviewView, SECTION_CONTOUR_VOXELS, SECTION_INSIDE_COLOR, SECTION_OUTSIDE_COLOR,
    STEP_COUNT_SCALE, SectionAxis, SectionView,
};

/// Space between the toolbar and the top of the 3D view, in logical pixels.
const MARGIN: f32 = 8.0;

/// Size of the view modes' icons, in logical pixels.
const ICON_SIZE: f32 = 18.0;

/// A font family of egui's own emoji-icon-font alone. egui draws emoji from Noto Emoji
/// first, whose movie camera stands on a tripod; this font's is the camera with two reels
/// on top that the camera menu shows.
const ICON_FAMILY: &str = "icons";

/// The camera menu's icon: a movie camera.
const CAMERA_ICON: &str = "🎥";

/// The view modes: each one's icon in the dropdown, and its name, shown as a tooltip.
const VIEWS: [(PreviewView, &str, &str); 2] = [
    (PreviewView::Shaded, "☀", "Shaded"),
    (PreviewView::StepCount, "🔥", "Step count"),
];

/// The axes the section can be square to, with their labels.
const AXES: [(SectionAxis, &str); 3] = [
    (SectionAxis::X, "X"),
    (SectionAxis::Y, "Y"),
    (SectionAxis::Z, "Z"),
];

fn icon(view: PreviewView) -> egui::RichText {
    let icon = VIEWS
        .iter()
        .find(|(mode, ..)| *mode == view)
        .map_or("", |(_, icon, _)| icon);
    egui::RichText::new(icon).size(ICON_SIZE)
}

/// Draws the toolbar centred over `view`, the part of the window the 3D view covers, and
/// switches `preview` when a mode is picked and `section` when it is changed. The camera's
/// views and the list of controls are sent as actions.
pub(super) fn draw_toolbar(
    ctx: &egui::Context,
    view: egui::Rect,
    preview: &mut ResMut<PreviewView>,
    section: &mut ResMut<SectionView>,
    ruler: &mut ResMut<Ruler>,
    requests: &mut MessageWriter<Action>,
) {
    let mut chosen = **preview;
    let mut cut = **section;
    let mut measuring = ruler.enabled;
    egui::Area::new(egui::Id::new("toolbar"))
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(egui::pos2(view.center().x, view.top() + MARGIN))
        .show(ctx, |ui| {
            egui::Frame::window(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Icons only: the closed dropdown and each mode name themselves in
                    // tooltips.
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
                    ui.separator();
                    section_controls(ui, &mut cut);
                    ui.separator();
                    ui.toggle_value(&mut measuring, egui::RichText::new("📏").size(ICON_SIZE))
                        .on_hover_text("Ruler: click two points on the model");
                    ui.separator();
                    camera_menu(ui, requests);
                    if ui
                        .button(egui::RichText::new("?").size(ICON_SIZE))
                        .on_hover_text(Action::Help.hint())
                        .clicked()
                    {
                        requests.write(Action::Help);
                    }
                });
            });
        });
    // Only a change marks them changed, as that rewrites every preview's material.
    if chosen != **preview {
        **preview = chosen;
    }
    if cut != **section {
        **section = cut;
    }
    if measuring != ruler.enabled {
        ruler.enabled = measuring;
    }
}

/// Turns the section on and off and, while it is on, picks its axis, which side is cut
/// away, and where it crosses the grid.
fn section_controls(ui: &mut egui::Ui, section: &mut SectionView) {
    ui.toggle_value(
        &mut section.enabled,
        egui::RichText::new("✂").size(ICON_SIZE),
    )
    .on_hover_text("Section");
    if !section.enabled {
        return;
    }
    for (axis, label) in AXES {
        if ui
            .selectable_label(section.axis() == Some(axis), label)
            .on_hover_text(format!("Cut square to {label}"))
            .clicked()
        {
            section.direction = axis.unit();
        }
    }
    ui.toggle_value(&mut section.flipped, "↔")
        .on_hover_text("Cut away the other side");
    ui.add(egui::Slider::new(&mut section.position, 0.0..=1.0).show_value(false))
        .on_hover_text("Where the section crosses the grid");
}

/// Adds [`ICON_FAMILY`] to the editor's fonts. They take effect from egui's next frame.
pub(super) fn add_icon_font(mut contexts: EguiContexts, mut added: Local<bool>) -> Result {
    if *added {
        return Ok(());
    }
    let mut fonts = egui::FontDefinitions::default();
    fonts.families.insert(
        egui::FontFamily::Name(ICON_FAMILY.into()),
        vec!["emoji-icon-font".into()],
    );
    contexts.ctx_mut()?.set_fonts(fonts);
    *added = true;
    Ok(())
}

/// The camera menu's icon, in [`ICON_FAMILY`] once egui has it.
fn camera_icon(ui: &egui::Ui) -> egui::RichText {
    let family = egui::FontFamily::Name(ICON_FAMILY.into());
    let icon = egui::RichText::new(CAMERA_ICON).size(ICON_SIZE);
    if ui.fonts(|fonts| fonts.families().contains(&family)) {
        icon.family(family)
    } else {
        icon
    }
}

/// A menu of the camera's views, each with its key.
fn camera_menu(ui: &mut egui::Ui, requests: &mut MessageWriter<Action>) {
    ui.menu_button(camera_icon(ui), |ui| {
        for action in [
            Action::FrameAll,
            Action::ViewFront,
            Action::ViewSide,
            Action::ViewTop,
        ] {
            let button =
                egui::Button::new(action.name()).shortcut_text(action.keys().unwrap_or_default());
            if ui.add(button).clicked() {
                requests.write(action);
            }
        }
    })
    .response
    .on_hover_text("Camera");
}

/// Draws the key centred at the bottom of `view`, the part of the window the 3D view
/// covers: a legend for each thing shown that has one, or nothing.
pub(super) fn draw_legends(
    ctx: &egui::Context,
    view: egui::Rect,
    preview: PreviewView,
    section: &SectionView,
) {
    let step_count = preview == PreviewView::StepCount;
    if !step_count && !section.enabled {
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
                if section.enabled {
                    section_legend(ui);
                }
            });
        });
}

/// The section plane's colours, with the spacing of its lines.
fn section_legend(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        for (color, name) in [
            (SECTION_INSIDE_COLOR, "inside"),
            (SECTION_OUTSIDE_COLOR, "outside"),
        ] {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
            let [r, g, b] = color;
            ui.painter()
                .rect_filled(rect, 2.0, egui::Rgba::from_rgb(r, g, b));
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
