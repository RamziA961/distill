//! The toolbar centred at the top of the 3D view: how the raymarched
//! preview is shown, or the source mesh in its place, the section through it, the measuring tools, the light, the floor, and
//! the list of controls.

use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_egui::egui;
use distill_bevy::{PreviewView, SectionAxis, SectionView, ThinWalls};

use super::{
    icon::Icon,
    legends::section_swatches,
    measure::{Measure, ModelTotals, Tool},
};
use crate::{
    keymap::Action,
    lighting::CameraLight,
    scene::{FloorSpacing, ShowFloor},
    source_view::ShowSource,
};

/// Space between the toolbar or the key and the edge of the 3D view, in logical pixels.
pub(super) const MARGIN: f32 = 8.0;

/// The view modes: each one's icon in the dropdown, and its name, shown as a tooltip.
const VIEWS: [(PreviewView, Icon, &str); 4] = [
    (PreviewView::Shaded, Icon::Shaded, "Shaded"),
    (PreviewView::StepCount, Icon::StepCount, "Step count"),
    (PreviewView::ThinWalls, Icon::ThinWalls, "Thin walls"),
    (
        PreviewView::Sign,
        Icon::Sign,
        "Sign: an x-ray of the inside",
    ),
];

/// The axes the section can be square to, with their labels.
const AXES: [(SectionAxis, &str); 3] = [
    (SectionAxis::X, "X"),
    (SectionAxis::Y, "Y"),
    (SectionAxis::Z, "Z"),
];

fn icon(view: PreviewView) -> egui::RichText {
    let (_, icon, _) = (VIEWS.iter())
        .find(|(mode, ..)| *mode == view)
        .expect("every view is listed");
    icon.large()
}

/// What the 3D view shows: what the toolbar changes, and the key explains.
#[derive(SystemParam)]
pub(super) struct Shown<'w> {
    pub(super) preview: ResMut<'w, PreviewView>,
    pub(super) thin: ResMut<'w, ThinWalls>,
    pub(super) section: ResMut<'w, SectionView>,
    pub(super) measure: ResMut<'w, Measure>,
    pub(super) camera_light: ResMut<'w, CameraLight>,
    pub(super) source: Res<'w, ShowSource>,
    pub(super) floor: ResMut<'w, ShowFloor>,
    pub(super) floor_spacing: Res<'w, FloorSpacing>,
    pub(super) totals: Res<'w, ModelTotals>,
}

/// Draws the toolbar centred over `view`, the part of the window the 3D view covers, and
/// changes `shown` as its controls are used. The list of controls is sent as an action.
/// Gives where it is.
pub(super) fn draw_toolbar(
    ctx: &egui::Context,
    view: egui::Rect,
    shown: &mut Shown,
    requests: &mut MessageWriter<Action>,
) -> egui::Rect {
    let mut chosen = *shown.preview;
    let mut threshold = shown.thin.threshold;
    let mut cut = *shown.section;
    let mut tool = *shown.measure;
    let mut camera_light = *shown.camera_light;
    let mut floor = *shown.floor;
    let toolbar = egui::Area::new(egui::Id::new("toolbar"))
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(egui::pos2(view.center().x, view.top() + MARGIN))
        .show(ctx, |ui| {
            egui::Frame::window(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    source_toggle(ui, *shown.source, requests);
                    ui.separator();
                    // These act on the result.
                    ui.add_enabled_ui(!shown.source.on, |ui| {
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
                        ui.toggle_value(&mut cut.enabled, Icon::Section.large())
                            .on_hover_text("Section");
                        ui.separator();
                        measure_tools(ui, &mut tool.0);
                    });
                    ui.separator();
                    let lit = shown.source.on || is_lit(chosen);
                    camera_light_toggle(ui, &mut camera_light.0, lit);
                    floor_toggle(ui, &mut floor.0, shown.floor_spacing.0);
                    if ui
                        .button(Icon::Help.large())
                        .on_hover_text(Action::Help.hint())
                        .clicked()
                    {
                        requests.write(Action::Help);
                    }
                });
                // On a row of its own, so the bar fits beside the panels of a small window.
                if cut.enabled && !shown.source.on {
                    ui.horizontal(|ui| section_controls(ui, &mut cut));
                }
            });
        });
    // Only a change marks them changed, as that rewrites every preview's material.
    shown.preview.set_if_neq(chosen);
    shown.section.set_if_neq(cut);
    shown.measure.set_if_neq(tool);
    shown.camera_light.set_if_neq(camera_light);
    shown.floor.set_if_neq(floor);
    if threshold != shown.thin.threshold {
        shown.thin.threshold = threshold;
    }
    toolbar.response.rect
}

/// Shows the source mesh in place of the result, or the result again.
fn source_toggle(ui: &mut egui::Ui, source: ShowSource, requests: &mut MessageWriter<Action>) {
    let button = egui::Button::selectable(source.on, Icon::SourceMesh.large());
    let hint = match source.on {
        true => "Show the result again",
        false => "Show the mesh it was made from",
    };
    let keys = Action::ShowSource.keys().unwrap_or_default();
    let toggle = ui
        .add_enabled(source.available, button)
        .on_hover_text(format!("{hint} ({keys})"))
        .on_disabled_hover_text("This object was not made from a mesh");
    if toggle.clicked() {
        requests.write(Action::ShowSource);
    }
}

/// Whether the lights light what `view` draws.
fn is_lit(view: PreviewView) -> bool {
    matches!(view, PreviewView::Shaded | PreviewView::ThinWalls)
}

/// Has the lights follow the camera or not, if what is shown is `lit`.
fn camera_light_toggle(ui: &mut egui::Ui, on: &mut bool, lit: bool) {
    ui.add_enabled_ui(lit, |ui| ui.toggle_value(on, Icon::CameraLight.large()))
        .inner
        .on_hover_text("Light from the camera")
        .on_disabled_hover_text("Light from the camera: this view is not lit");
}

/// Shows the floor or not, saying how far apart its lines are.
fn floor_toggle(ui: &mut egui::Ui, on: &mut bool, spacing: f32) {
    let mut hint = "Floor".to_string();
    if *on && spacing > 0.0 {
        let (faint, strong) = (power_of_ten(spacing), power_of_ten(spacing * 10.0));
        hint +=
            &format!(": faint lines are {faint} apart and strong ones {strong}, in model units");
    }
    ui.toggle_value(on, Icon::Floor.large()).on_hover_text(hint);
}

/// `value`, a power of ten but for rounding, without the digits rounding adds.
fn power_of_ten(value: f32) -> String {
    let decimals = (-value.log10().round()).max(0.0) as usize;
    format!("{value:.decimals$}")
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

/// Picks the section's axis, which side is cut away, and where it crosses the grid.
fn section_controls(ui: &mut egui::Ui, section: &mut SectionView) {
    for (axis, label) in AXES {
        if ui
            .selectable_label(section.axis() == Some(axis), label)
            .on_hover_text(format!("Cut square to {label}"))
            .clicked()
        {
            section.direction = axis.unit();
        }
    }
    ui.toggle_value(&mut section.flipped, Icon::Flip.glyph())
        .on_hover_text("Cut away the other side");
    ui.add(egui::Slider::new(&mut section.position, 0.0..=1.0).show_value(false))
        .on_hover_text("Where the section crosses the grid");
    section_swatches(ui);
}

/// Turns the measuring tools on and off, one at a time.
fn measure_tools(ui: &mut egui::Ui, tool: &mut Option<Tool>) {
    let current = *tool;
    let ruler = ui
        .selectable_label(current == Some(Tool::Ruler), Icon::Ruler.large())
        .on_hover_text("Ruler: click two points on the model");
    let gauge = ui
        .selectable_label(current == Some(Tool::Gauge), Icon::Thickness.large())
        .on_hover_text(
            "Thickness: the wall under the cursor and the gaps either side; click to keep it",
        );
    for (which, response) in [(Tool::Ruler, ruler), (Tool::Gauge, gauge)] {
        if response.clicked() {
            *tool = (current != Some(which)).then_some(which);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powers_of_ten_are_written_plainly() {
        let written = [0.000_999_9, 0.1, 1.0, 1000.0].map(power_of_ten);
        assert_eq!(written, ["0.001", "0.1", "1", "1000"]);
    }
}
