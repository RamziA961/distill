//! The toolbar centred at the top of the 3D view, one row of controls: how the raymarched
//! preview is shown, the section through it, the measuring tools, the camera's views, and
//! the list of controls.

use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_egui::{EguiContexts, egui};
use distill_bevy::{PreviewView, SectionAxis, SectionView, ThinWalls};

use super::measure::{Measure, ModelTotals, Tool};
use crate::{keymap::Action, lighting::CameraLight};

/// Space between the toolbar or the key and the edge of the 3D view, in logical pixels.
pub(super) const MARGIN: f32 = 8.0;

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

/// What the 3D view shows: what the toolbar changes, and the key explains.
#[derive(SystemParam)]
pub(super) struct Shown<'w> {
    pub(super) preview: ResMut<'w, PreviewView>,
    pub(super) thin: ResMut<'w, ThinWalls>,
    pub(super) section: ResMut<'w, SectionView>,
    pub(super) measure: ResMut<'w, Measure>,
    pub(super) camera_light: ResMut<'w, CameraLight>,
    pub(super) totals: Res<'w, ModelTotals>,
}

/// Draws the toolbar centred over `view`, the part of the window the 3D view covers, and
/// changes `shown` as its controls are used. The camera's views and the list of controls
/// are sent as actions.
pub(super) fn draw_toolbar(
    ctx: &egui::Context,
    view: egui::Rect,
    shown: &mut Shown,
    requests: &mut MessageWriter<Action>,
) {
    let mut chosen = *shown.preview;
    let mut threshold = shown.thin.threshold;
    let mut cut = *shown.section;
    let mut tool = *shown.measure;
    let mut camera_light = *shown.camera_light;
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
                    measure_tools(ui, &mut tool.0);
                    ui.separator();
                    camera_menu(ui, requests);
                    camera_light_toggle(ui, &mut camera_light.0, chosen);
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
    shown.preview.set_if_neq(chosen);
    shown.section.set_if_neq(cut);
    shown.measure.set_if_neq(tool);
    shown.camera_light.set_if_neq(camera_light);
    if threshold != shown.thin.threshold {
        shown.thin.threshold = threshold;
    }
}

/// Has the lights follow the camera or not, in the views that are lit.
fn camera_light_toggle(ui: &mut egui::Ui, on: &mut bool, view: PreviewView) {
    let lit = matches!(view, PreviewView::Shaded | PreviewView::ThinWalls);
    let torch = egui::RichText::new("🔦").size(ICON_SIZE);
    ui.add_enabled_ui(lit, |ui| ui.toggle_value(on, torch))
        .inner
        .on_hover_text("Light from the camera")
        .on_disabled_hover_text("Light from the camera: this view is not lit");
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
