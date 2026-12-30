//! What the editor shows in the mode for the exported mesh: its tools in the toolbar, and in the
//! corner of the view the number of triangles and a list of what is wrong with them.

use bevy_egui::egui;
use strum::IntoEnumIterator;

use super::{
    legends::{size_and_volume, swatch},
    progress::spinner,
};
use crate::{
    lengths::Lengths,
    output::OFFERS_SHARP_EDGES,
    ui::{
        export_panel::edges_name,
        theme::{self, Icon},
    },
    view::exported_view::{ExportedView, Found, Kind, Marking, MeshTools, Progress},
};

/// The width of the list of problems, and of the reason why there is no mesh, in logical pixels.
const WIDTH: f32 = 250.0;

/// What the problems of this kind are called, and what that means.
fn words(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Hole => (
            "Open edges",
            "Edges with only one triangle, which are those around holes",
        ),
        Kind::Crowded => ("Crowded edges", "Edges with more than two triangles"),
        Kind::Turned => (
            "Turned edges",
            "Edges between two triangles of which one faces inwards",
        ),
        Kind::Fold => (
            "Folds",
            "Neighbouring triangles that lie on each other, like folded paper",
        ),
        Kind::Sliver => (
            "Slivers",
            "Triangles that are hardly more than a line, which are mostly harmless",
        ),
    }
}

/// Draws the tools for the mesh.
pub(super) fn tools(ui: &mut egui::Ui, tools: &mut MeshTools) {
    if OFFERS_SHARP_EDGES {
        for (sharp, hint) in [
            (false, "Made from the voxels"),
            (true, "Made from the scripts themselves"),
        ] {
            ui.selectable_value(&mut tools.sharp_edges, sharp, edges_name(sharp))
                .on_hover_text(hint);
        }
        ui.separator();
    }
    ui.toggle_value(&mut tools.wireframe, Icon::Wireframe.large())
        .on_hover_text("Wireframe: the edges of the triangles, once they are large enough to see");
    let is_on = tools.problems.is_some();
    let problems = ui.selectable_label(is_on, Icon::Problems.large());
    if problems
        .on_hover_text("Problems: mark what is wrong")
        .clicked()
    {
        tools.problems = (!is_on).then(Marking::default);
    }
}

/// Says how far the mesh has got, or how many triangles it has, its size and its volume. If the tool for it is on, also lists
/// the problems.
pub(super) fn legend(
    ui: &mut egui::Ui,
    view: &ExportedView,
    tools: &mut MeshTools,
    lengths: Lengths,
) {
    match view.progress() {
        Progress::Making => {
            ui.horizontal(|ui| {
                spinner(ui);
                ui.label("Making the mesh…");
            });
        }
        Progress::Failed(error) => {
            ui.set_max_width(WIDTH);
            theme::message(ui, theme::Tone::Error, &error.to_string());
        }
        Progress::Done(found) => {
            if let Some(marking) = &mut tools.problems {
                problems(ui, found, marking);
            }
            let text = format!("{} triangles", grouped(found.triangles));
            theme::over_view(ui, text, false, "How many triangles an export writes");
            size_and_volume(ui, found.totals, false, lengths);
        }
    }
}

/// The list of problems. Clicking a kind marks all of them in the view, and the arrows then go from
/// one to the next.
fn problems(ui: &mut egui::Ui, found: &Found, marking: &mut Marking) {
    egui::Frame::window(ui.style()).show(ui, |ui| {
        ui.set_width(WIDTH);
        for kind in Kind::iter() {
            ui.horizontal(|ui| {
                ui.set_height(theme::ROW_HEIGHT);
                match found.count(kind) {
                    0 => absent(ui, kind),
                    count => present(ui, kind, count, marking),
                }
            });
        }
    });
}

/// The row of a kind of problem that the mesh does not have.
fn absent(ui: &mut egui::Ui, kind: Kind) {
    let (name, hint) = words(kind);
    let done = egui::RichText::new(Icon::Done.glyph()).color(theme::SUCCESS.color);
    ui.add(egui::Label::new(done).selectable(false));
    let name = egui::RichText::new(name).weak();
    ui.add(egui::Label::new(name).selectable(false))
        .on_hover_text(hint);
}

/// The row of a kind of problem that the mesh has `count` of.
fn present(ui: &mut egui::Ui, kind: Kind, count: usize, marking: &mut Marking) {
    let (name, hint) = words(kind);
    swatch(ui, kind.color());
    let name = ui.selectable_label(marking.has(kind), name);
    if name.on_hover_text(hint).clicked() {
        marking.toggle(kind);
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if marking.has(kind) {
            for (icon, forward, hint) in [
                (Icon::Next, true, "Look at the next one"),
                (Icon::Previous, false, "Look at the one before"),
            ] {
                let arrow = ui.small_button(icon.glyph()).on_hover_text(hint);
                if arrow.clicked() {
                    marking.look_at_next(kind, count, forward);
                }
            }
        }
        let picked = marking.picked().filter(|picked| picked.kind == kind);
        let count = grouped(count);
        ui.label(match picked {
            Some(picked) => format!("{} of {count}", grouped(picked.index + 1)),
            None => count,
        });
    });
}

/// `number` with a comma between every three digits.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_numbers_are_split_in_threes() {
        let texts = [0, 98, 1593, 100_000, 2_929_152].map(grouped);
        assert_eq!(texts, ["0", "98", "1,593", "100,000", "2,929,152"]);
    }
}
