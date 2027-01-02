//! The toolbar at the top of the 3D view, in the middle. It chooses the mode of the view, and has the
//! tools of that mode. Those for the field are the way it is drawn, the section, the measuring tools
//! and the light. Both meshes have a wireframe, and the exported mesh and the solid have a list of
//! problems. The floor and the list of controls are there in every mode.

use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_egui::egui;
use distill_bevy::{PreviewView, SectionAxis, SectionView, ThinWalls};
use distill_solid::MappedFace;

use super::{
    exported,
    legends::section_swatches,
    measure::{Measure, Tool},
    progress::{MAKING_MESH, MAKING_SOLID},
    size::SizeLabel,
};
use crate::{
    action::Action,
    lengths::{self, Lengths},
    measure::ModelTotals,
    object::OpenObject,
    ui::{
        length_field::length_field,
        theme::{Icon, space},
    },
    view::{
        exported_view::{ExportedTools, ExportedView, Progress, SolidFaces},
        lighting::CameraLight,
        mode::{Mode, Modes, OFFERS_SOLID},
        scene::{FloorSpacing, ShowFloor},
        triangles::ShowEdges,
    },
};

/// The space between the edge of the 3D view and the toolbar or the key, in logical pixels.
pub(super) const MARGIN: f32 = space::MEDIUM;

/// The view modes, each with its icon for the dropdown, and its name, which is shown as a
/// tooltip.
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

/// The axes that the section can be perpendicular to, with their labels.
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

/// What the 3D view shows. The toolbar changes this, and the key explains it.
#[derive(SystemParam)]
pub(super) struct Shown<'w, 's> {
    pub(super) preview: ResMut<'w, PreviewView>,
    pub(super) thin: ResMut<'w, ThinWalls>,
    pub(super) section: ResMut<'w, SectionView>,
    pub(super) measure: ResMut<'w, Measure>,
    pub(super) camera_light: ResMut<'w, CameraLight>,
    pub(super) mode: ResMut<'w, Mode>,
    pub(super) exported: Res<'w, ExportedView>,
    pub(super) exported_tools: ResMut<'w, ExportedTools>,
    solids: Query<'w, 's, &'static SolidFaces>,
    edges: ResMut<'w, ShowEdges>,
    modes: Modes<'w, 's>,
    pub(super) floor: ResMut<'w, ShowFloor>,
    pub(super) floor_spacing: Res<'w, FloorSpacing>,
    pub(super) totals: Res<'w, ModelTotals>,
    object: Option<Res<'w, OpenObject>>,
    pub(super) size: Res<'w, SizeLabel>,
}

impl Shown<'_, '_> {
    pub(super) fn lengths(&self) -> Lengths {
        Lengths::new(self.object.as_ref().and_then(|object| object.model_unit()))
    }

    /// The face of the solid that the user has clicked.
    pub(super) fn selected_face(&self) -> Option<&MappedFace> {
        self.solids.iter().find_map(SolidFaces::selected)
    }

    /// What the view is waiting for, if it is to show something that is still being made.
    pub(super) fn waits_for(&self) -> Option<&'static str> {
        let text = match *self.mode {
            Mode::Mesh => MAKING_MESH,
            Mode::Solid => MAKING_SOLID,
            Mode::Field | Mode::Source => return None,
        };
        matches!(self.exported.progress(), Progress::Making).then_some(text)
    }
}

/// Draws the toolbar at the top of `view`, the part of the window that the 3D view covers, and
/// changes `shown` when its controls are used. The list of controls is opened by sending an
/// action. Returns the toolbar's position.
pub(super) fn draw_toolbar(
    ctx: &egui::Context,
    view: egui::Rect,
    shown: &mut Shown,
    requests: &mut MessageWriter<Action>,
) -> egui::Rect {
    let lengths = shown.lengths();
    let mut chosen = *shown.preview;
    let mut threshold = shown.thin.threshold;
    let mut cut = *shown.section;
    let mut tool = *shown.measure;
    let mut camera_light = *shown.camera_light;
    let mut floor = *shown.floor;
    let current = *shown.mode;
    let mut mode = current;
    let mut exported_tools = shown.exported_tools.clone();
    let mut edges = *shown.edges;
    let toolbar = egui::Area::new(egui::Id::new("toolbar"))
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(egui::pos2(view.center().x, view.top() + MARGIN))
        .show(ctx, |ui| {
            egui::Frame::window(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    mode_buttons(ui, &mut mode, &shown.modes);
                    ui.separator();
                    match current {
                        Mode::Field => {
                            // Only show icons. Tooltips give the names of the closed dropdown and
                            // of each view.
                            egui::ComboBox::from_id_salt("view mode")
                                .selected_text(icon(chosen))
                                .width(0.0)
                                .show_ui(ui, |ui| {
                                    for (view, _, name) in VIEWS {
                                        ui.selectable_value(&mut chosen, view, icon(view))
                                            .on_hover_text(name);
                                    }
                                })
                                .response
                                .on_hover_text("View mode");
                            if chosen == PreviewView::ThinWalls
                                && let Some(threshold) = threshold.as_mut()
                            {
                                thin_wall_threshold(ui, threshold, lengths);
                            }
                            ui.separator();
                            ui.toggle_value(&mut cut.enabled, Icon::Section.large())
                                .on_hover_text("Section");
                            ui.separator();
                            measure_tools(ui, &mut tool.0);
                            ui.separator();
                            camera_light_toggle(ui, &mut camera_light.0, is_lit(chosen));
                        }
                        Mode::Mesh => {
                            exported::tools(ui, &mut exported_tools, &mut edges.0);
                            ui.separator();
                        }
                        Mode::Solid => {
                            exported::problems_toggle(ui, &mut exported_tools);
                            ui.separator();
                        }
                        Mode::Source => {
                            wireframe_toggle(ui, &mut edges.0);
                            ui.separator();
                        }
                    }
                    floor_toggle(ui, &mut floor.0, shown.floor_spacing.0);
                    if ui
                        .button(Icon::Help.large())
                        .on_hover_text(Action::Help.hint())
                        .clicked()
                    {
                        requests.write(Action::Help);
                    }
                });
                // Put this on a separate row, so that the bar fits between the panels of a small
                // window.
                if cut.enabled && current == Mode::Field {
                    ui.horizontal(|ui| section_controls(ui, &mut cut));
                }
            });
        });
    // Only mark these as changed if they really changed, because that rewrites the material of
    // every preview.
    shown.preview.set_if_neq(chosen);
    shown.mode.set_if_neq(mode);
    shown.exported_tools.set_if_neq(exported_tools);
    shown.edges.set_if_neq(edges);
    shown.section.set_if_neq(cut);
    shown.measure.set_if_neq(tool);
    shown.camera_light.set_if_neq(camera_light);
    shown.floor.set_if_neq(floor);
    if threshold != shown.thin.threshold {
        shown.thin.threshold = threshold;
    }
    toolbar.response.rect
}

/// The buttons that choose the mode of the 3D view.
fn mode_buttons(ui: &mut egui::Ui, mode: &mut Mode, modes: &Modes) {
    let mut button = |to: Mode, icon: Icon, hint: &str, without: &str| {
        let button = egui::Button::selectable(*mode == to, icon.large());
        let button = ui
            .add_enabled(modes.has(to), button)
            .on_hover_text(hint)
            .on_disabled_hover_text(format!("{hint}. {without}"));
        if button.clicked() {
            *mode = to;
        }
    };
    button(Mode::Field, Icon::Field, "Field: what the steps made", "");
    let hint = "Mesh: the triangles that an export writes";
    button(Mode::Mesh, Icon::ExportedMesh, hint, "No object is open.");
    if OFFERS_SOLID {
        let hint = "Solid: whether CAD programs can get true faces, and what is in the way";
        button(Mode::Solid, Icon::Solid, hint, "No object is open.");
    }
    let keys = Action::ShowSource.keys().unwrap_or_default();
    let hint = format!("Source: the mesh that the object was made from ({keys})");
    let without = "This one was not made from a mesh.";
    button(Mode::Source, Icon::SourceMesh, &hint, without);
}

/// Whether the lights affect what `view` draws.
fn is_lit(view: PreviewView) -> bool {
    matches!(view, PreviewView::Shaded | PreviewView::ThinWalls)
}

/// A button that makes the lights follow the camera or not. It can only be used if what is shown
/// is `lit`.
fn camera_light_toggle(ui: &mut egui::Ui, on: &mut bool, lit: bool) {
    ui.add_enabled_ui(lit, |ui| ui.toggle_value(on, Icon::CameraLight.large()))
        .inner
        .on_hover_text("Light from the camera")
        .on_disabled_hover_text("Light from the camera: this view is not lit");
}

/// A button that shows or hides the edges of the triangles of a mesh.
pub(super) fn wireframe_toggle(ui: &mut egui::Ui, on: &mut bool) {
    ui.toggle_value(on, Icon::Wireframe.large())
        .on_hover_text("Wireframe: the edges of the triangles, once they are large enough to see");
}

/// A button that shows or hides the floor. It also says how far apart the floor's lines are.
fn floor_toggle(ui: &mut egui::Ui, on: &mut bool, spacing: f32) {
    let mut hint = "Floor".to_string();
    if *on && spacing > 0.0 {
        let (faint, strong) = (power_of_ten(spacing), power_of_ten(spacing * 10.0));
        hint +=
            &format!(": faint lines are {faint} apart and strong ones {strong}, in model units");
    }
    ui.toggle_value(on, Icon::Floor.large()).on_hover_text(hint);
}

/// `value`, which is a power of ten except for rounding errors, written without the extra digits
/// that rounding adds.
fn power_of_ten(value: f32) -> String {
    let decimals = (-value.log10().round()).max(0.0) as usize;
    format!("{value:.decimals$}")
}

/// The field for the threshold of the thin-wall view, which is in model units, shown as `lengths`
/// are.
fn thin_wall_threshold(ui: &mut egui::Ui, threshold: &mut f32, lengths: Lengths) {
    let shown = lengths::rounded(f64::from(lengths.shown(*threshold)), 6);
    let range = f64::from(lengths.shown(1e-6))..=f64::from(f32::MAX);
    let (field, typed) = length_field(ui, shown, range, &lengths.suffix());
    field.on_hover_text(format!(
        "Mark walls thinner than this, in {}",
        lengths.unit()
    ));
    if let Some(typed) = typed {
        *threshold = lengths.in_model_units(typed as f32);
    }
}

/// The controls for the section's axis, for the side that is cut away, and for its position in
/// the grid.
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

/// The buttons that turn the measuring tools on and off. Only one tool can be on.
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
