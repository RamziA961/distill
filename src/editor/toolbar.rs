//! The toolbar centred at the top of the 3D view, one row of controls: how the raymarched
//! preview is shown, the section through it, the camera's views, and the list of controls. The legends of what is shown are in a
//! key centred at the bottom of the 3D view, so the toolbar keeps its width as views change.

use super::measure::{Measure, ModelTotals, Tool, decimals, number};
use crate::keymap::Action;
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use distill_bevy::{
    PreviewView, SECTION_CONTOUR_VOXELS, SECTION_INSIDE_COLOR, SECTION_OUTSIDE_COLOR,
    SIGN_EDGE_COLOR, SIGN_SCALE_VOXELS, SIGN_THICK_COLOR, SIGN_THIN_COLOR, STEP_COUNT_SCALE,
    SectionAxis, SectionView, ThinWalls,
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
const VIEWS: [(PreviewView, &str, &str); 4] = [
    (PreviewView::Shaded, "☀", "Shaded"),
    (PreviewView::StepCount, "🔥", "Step count"),
    (PreviewView::ThinWalls, "⚠", "Thin walls"),
    (PreviewView::Sign, "👁", "Sign: an x-ray of the inside"),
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
    thin: &mut ResMut<ThinWalls>,
    section: &mut ResMut<SectionView>,
    measure: &mut ResMut<Measure>,
    requests: &mut MessageWriter<Action>,
) {
    let mut chosen = **preview;
    let mut threshold = thin.threshold;
    let mut cut = **section;
    let mut tool = measure.0;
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
                    if chosen == PreviewView::ThinWalls
                        && let Some(threshold) = threshold.as_mut()
                    {
                        thin_wall_threshold(ui, threshold);
                    }
                    ui.separator();
                    section_controls(ui, &mut cut);
                    ui.separator();
                    measure_tools(ui, &mut tool);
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
    if tool != measure.0 {
        measure.0 = tool;
    }
    if threshold != thin.threshold {
        thin.threshold = threshold;
    }
}

/// The thickness under which the thin-wall view marks a wall, in model units: dragged by a
/// hundredth of itself a pixel, as models come in any units.
fn thin_wall_threshold(ui: &mut egui::Ui, threshold: &mut f32) {
    let speed = *threshold * 0.01;
    ui.add(
        egui::DragValue::new(threshold)
            .speed(speed)
            .range(1e-6..=f32::MAX)
            .max_decimals(4),
    )
    .on_hover_text("Mark walls thinner than this, in model units");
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

/// Turns the measuring tools on and off, one at a time.
fn measure_tools(ui: &mut egui::Ui, tool: &mut Option<Tool>) {
    let current = *tool;
    let ruler = ui
        .selectable_label(
            current == Some(Tool::Ruler),
            egui::RichText::new("📏").size(ICON_SIZE),
        )
        .on_hover_text("Ruler: click two points on the model");
    let gauge = gauge_button(ui, current == Some(Tool::Gauge)).on_hover_text(
        "Thickness: the wall under the cursor and the gaps either side; click to keep it",
    );
    for (which, response) in [(Tool::Ruler, ruler), (Tool::Gauge, gauge)] {
        if response.clicked() {
            *tool = (current != Some(which)).then_some(which);
        }
    }
}

/// A button showing a thickness gauge, two walls with an arrow between them, which no
/// bundled font has. It is the size of the toolbar's other icons: an icon drawn
/// transparent sizes it.
fn gauge_button(ui: &mut egui::Ui, selected: bool) -> egui::Response {
    let response = ui.selectable_label(
        selected,
        egui::RichText::new("📏")
            .size(ICON_SIZE)
            .color(egui::Color32::TRANSPARENT),
    );
    let color = ui
        .style()
        .interact_selectable(&response, selected)
        .fg_stroke
        .color;
    let stroke = egui::Stroke::new(1.5, color);
    let icon = egui::Rect::from_center_size(
        response.rect.center(),
        egui::vec2(ICON_SIZE * 0.85, ICON_SIZE * 0.7),
    );
    let painter = ui.painter();
    // The walls.
    for x in [icon.left(), icon.right()] {
        painter.line_segment(
            [egui::pos2(x, icon.top()), egui::pos2(x, icon.bottom())],
            stroke,
        );
    }
    // The arrow between them, its heads touching the walls.
    let (left, right) = (icon.left() + 2.5, icon.right() - 2.5);
    let y = icon.center().y;
    let head = ICON_SIZE * 0.18;
    painter.line_segment([egui::pos2(left, y), egui::pos2(right, y)], stroke);
    for (tip, back) in [(left, left + head), (right, right - head)] {
        for side in [-head, head] {
            painter.line_segment([egui::pos2(tip, y), egui::pos2(back, y + side)], stroke);
        }
    }
    response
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
    thin: &ThinWalls,
    totals: &ModelTotals,
) {
    let step_count = preview == PreviewView::StepCount;
    let sign = preview == PreviewView::Sign;
    let thin_walls = (preview == PreviewView::ThinWalls)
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

/// The model's size and volume, in model units: the size's three numbers to the decimals
/// that give the largest four significant figures. The numbers are dimmed while they are
/// worked out again.
fn totals_legend(ui: &mut egui::Ui, totals: &ModelTotals) {
    let Some(found) = totals.totals else {
        return;
    };
    let pair = |size: Vec2| {
        let places = decimals(size.max_element());
        format!("{:.places$} × {:.places$}", size.x, size.y)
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
                Some(size) => {
                    let places = decimals(size.max_element());
                    format!(
                        "{:.places$} × {:.places$} × {:.places$}",
                        size.x, size.y, size.z
                    )
                }
                None => "no solid".to_string(),
            }));
            ui.end_row();
            ui.weak("Volume");
            ui.label(value(number(found.volume)));
            ui.end_row();
            if let Some(section) = totals.section {
                ui.weak("Section");
                ui.label(pair(section));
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

/// The sign view's ramp, from a little inside the solid to a lot, and its colour for a sign
/// error.
fn sign_legend(ui: &mut egui::Ui) {
    let rgb = |[r, g, b]: [f32; 3]| egui::Color32::from(egui::Rgba::from_rgb(r, g, b));
    ui.horizontal(|ui| {
        ui.small("inside: 0");
        let (rect, _) = ui.allocate_exact_size(egui::vec2(96.0, 8.0), egui::Sense::hover());
        let steps = 24;
        let voxels = 3.0 * SIGN_SCALE_VOXELS;
        for i in 0..steps {
            let along = (i as f32 + 0.5) / steps as f32;
            let h = 1.0 - (-along * voxels / SIGN_SCALE_VOXELS).exp();
            let [a, b] = [SIGN_THIN_COLOR, SIGN_THICK_COLOR];
            let mixed = [0, 1, 2].map(|c| a[c] + (b[c] - a[c]) * h);
            let left = rect.left() + rect.width() * i as f32 / steps as f32;
            let slice = egui::Rect::from_min_max(
                egui::pos2(left, rect.top()),
                egui::pos2(left + rect.width() / steps as f32 + 0.5, rect.bottom()),
            );
            ui.painter().rect_filled(slice, 0.0, rgb(mixed));
        }
        ui.small(format!("{voxels} voxels"));
        let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 2.0, rgb(SIGN_EDGE_COLOR));
        ui.small("inside at the grid's edge: a sign error");
    });
}

/// The thin-wall ramp, from red for the thinnest to yellow near the threshold.
fn thin_walls_legend(ui: &mut egui::Ui, threshold: f32) {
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
            ui.painter()
                .rect_filled(slice, 0.0, egui::Rgba::from_rgb(1.0, 0.85 * h, 0.0));
        }
        ui.small(number(threshold));
        ui.weak(egui::RichText::new("· walls under this are marked").small());
    });
}

/// The shader's ramp at `h` from 0 to 1: blue, through green, to red.
fn ramp(h: f32) -> egui::Color32 {
    egui::Rgba::from_rgb(h, 4.0 * h * (1.0 - h), 1.0 - h).into()
}
