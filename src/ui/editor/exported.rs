//! What the editor shows in the modes for the exported mesh and for the solid: the tools for the mesh
//! in the toolbar, and in the corner of the view how many triangles or faces there are, with a list
//! of what is wrong, and what the selected face is.

use bevy_egui::egui;
use distill_solid::{MappedFace, Shape};

use super::{
    legends::{size_and_volume, swatch},
    toolbar::wireframe_toggle,
};
use crate::{
    lengths::Lengths,
    ui::{
        export_panel::edges_name,
        theme::{self, Icon},
    },
    view::{
        exported_view::{ExportedTools, ExportedView, Found, Kind, MadeOf, Marking, Progress},
        mode::OFFERS_SOLID,
    },
};

/// The width of the list of problems, and of the reason why there is nothing to show, in logical
/// pixels.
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
        Kind::Crossing => (
            "Crossings",
            "Triangles that cut through each other, which CAD programs can refuse",
        ),
        Kind::Fold => (
            "Folds",
            "Neighbouring triangles that lie on each other, like folded paper, and are mostly too \
             small to see",
        ),
        Kind::Sliver => (
            "Slivers",
            "Triangles that are hardly more than a line, which are mostly harmless",
        ),
        Kind::InSolid(kind) => (kind.name(), kind.meaning()),
    }
}

/// Draws the tools for the mesh.
pub(super) fn tools(ui: &mut egui::Ui, tools: &mut ExportedTools, edges: &mut bool) {
    for (sharp, hint) in [
        (false, "Made from the voxels"),
        (true, "Made from the scripts themselves"),
    ] {
        ui.selectable_value(&mut tools.sharp_edges, sharp, edges_name(sharp))
            .on_hover_text(hint);
    }
    ui.separator();
    wireframe_toggle(ui, edges);
    problems_toggle(ui, tools);
}

/// A button that shows or hides the list of problems, and what marks them in the view.
pub(super) fn problems_toggle(ui: &mut egui::Ui, tools: &mut ExportedTools) {
    let is_on = tools.problems.is_some();
    let problems = ui.selectable_label(is_on, Icon::Problems.large());
    if problems
        .on_hover_text("Problems: mark what is wrong")
        .clicked()
    {
        tools.problems = (!is_on).then(Marking::default);
    }
}

/// Says how many triangles or faces there are, and the size and volume, or why there is nothing to
/// show. Lists the problems if that tool is on, and describes the face that is `selected`.
pub(super) fn legend(
    ui: &mut egui::Ui,
    view: &ExportedView,
    tools: &mut ExportedTools,
    selected: Option<&MappedFace>,
    lengths: Lengths,
) {
    match view.progress() {
        // The spinner in the other corner says so.
        Progress::Making => {}
        Progress::Failed(error) => {
            ui.set_max_width(WIDTH);
            theme::message(ui, theme::Tone::Error, &error.to_string());
        }
        Progress::Done(found) => {
            if let Some(marking) = &mut tools.problems {
                problems(ui, found, marking);
                ui.add_space(theme::space::MEDIUM);
            }
            // The condition leaves the words out of a build that has no solids.
            if OFFERS_SOLID && let Some(face) = selected {
                let (text, hint) = described(face, lengths);
                theme::over_view(ui, text, false, hint);
            }
            let (text, hint) = match found.made_of {
                MadeOf::Triangles(count) => (
                    format!("{} triangles", grouped(count)),
                    "How many triangles an export writes",
                ),
                MadeOf::Faces(count) => (
                    format!("{} faces", grouped(count)),
                    "How many flat and round faces there are. Click one to see what it is.",
                ),
            };
            theme::over_view(ui, text, false, hint);
            size_and_volume(ui, found.totals, false, lengths);
        }
    }
}

/// What a face is and its size, and what that means.
fn described(face: &MappedFace, lengths: Lengths) -> (String, &'static str) {
    let length = |length: f64| lengths.text(length as f32);
    let (name, size, hint) = match face.shape {
        Shape::Flat => (
            "Flat face",
            format!("area {}", lengths.area(face.area as f32)),
            "A flat side of the model",
        ),
        Shape::Hole { radius } => (
            "Hole",
            format!("diameter {}", length(2.0 * radius)),
            "The side of a round hole",
        ),
        Shape::Post { radius } => (
            "Round side",
            format!("diameter {}", length(2.0 * radius)),
            "The side of something round, such as a post",
        ),
        Shape::InnerRound { radius } => (
            "Rounded corner",
            format!("radius {}", length(radius)),
            "It curves inwards, such as the end of a slot",
        ),
        Shape::OuterRound { radius } => (
            "Rounded edge",
            format!("radius {}", length(radius)),
            "It curves outwards, such as the rounded edge of a box",
        ),
        Shape::Cone { angle } => (
            "Cone",
            format!("{:.1}° from its axis", angle.to_degrees()),
            "The side of a cone, such as the bevel around a hole",
        ),
        Shape::Ball { radius } => (
            "Ball",
            format!("radius {}", length(radius)),
            "A part of the surface of a ball",
        ),
        Shape::BallPocket { radius } => (
            "Round pocket",
            format!("radius {}", length(radius)),
            "A hollow in the shape of a ball",
        ),
        Shape::Ring { radius } => (
            "Ring",
            format!("radius {}", length(radius)),
            "A rounded edge that runs around an axis, such as the fillet around a post",
        ),
    };
    (format!("{name}  ·  {size}"), hint)
}

/// The list of problems. Clicking a kind marks all of them in the view, and the arrows then go from
/// one to the next.
fn problems(ui: &mut egui::Ui, found: &Found, marking: &mut Marking) {
    egui::Frame::window(ui.style()).show(ui, |ui| {
        ui.set_width(WIDTH);
        if let MadeOf::Faces(_) = found.made_of {
            solid_verdict(ui, found.problems().next().is_none());
        }
        for (kind, count) in found.problems() {
            ui.horizontal(|ui| {
                ui.set_height(theme::ROW_HEIGHT);
                match count {
                    0 => absent(ui, kind),
                    count => present(ui, kind, count, marking),
                }
            });
            if let Kind::InSolid(kind) = kind {
                ui.add(egui::Label::new(egui::RichText::new(kind.help()).weak()).wrap());
            }
        }
    });
}

/// Says whether the model can become a solid. If it cannot, the list of what is in the way follows.
fn solid_verdict(ui: &mut egui::Ui, is_solid: bool) {
    if is_solid {
        ui.horizontal(|ui| {
            done_mark(ui);
            ui.add(egui::Label::new("A solid with true faces").selectable(false))
                .on_hover_text("Nothing is in the way, and the faces are the same as the model");
        });
    } else {
        ui.add(egui::Label::new("Not a solid yet, because of:").selectable(false))
            .on_hover_text("More can turn up once these are solved");
    }
}

fn done_mark(ui: &mut egui::Ui) {
    let done = egui::RichText::new(Icon::Done.glyph()).color(theme::SUCCESS.color);
    ui.add(egui::Label::new(done).selectable(false));
}

/// The row of a kind of problem that the mesh does not have.
fn absent(ui: &mut egui::Ui, kind: Kind) {
    let (name, hint) = words(kind);
    done_mark(ui);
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
    use distill_core::{LengthUnit, ModelUnit};

    use super::*;

    /// A model unit is 10 mm long here.
    #[test]
    fn a_face_has_the_size_that_a_drawing_gives() {
        let unit = ModelUnit::new(10.0, LengthUnit::Millimetres).unwrap();
        let radius = 0.6;
        let angle = std::f64::consts::FRAC_PI_4;
        for (shape, expected) in [
            (Shape::Flat, "Flat face  ·  area 200.0 mm²"),
            (Shape::Hole { radius }, "Hole  ·  diameter 12.00 mm"),
            (Shape::Post { radius }, "Round side  ·  diameter 12.00 mm"),
            (
                Shape::InnerRound { radius },
                "Rounded corner  ·  radius 6.000 mm",
            ),
            (
                Shape::OuterRound { radius },
                "Rounded edge  ·  radius 6.000 mm",
            ),
            (Shape::Cone { angle }, "Cone  ·  45.0° from its axis"),
            (Shape::Ball { radius }, "Ball  ·  radius 6.000 mm"),
            (
                Shape::BallPocket { radius },
                "Round pocket  ·  radius 6.000 mm",
            ),
            (Shape::Ring { radius }, "Ring  ·  radius 6.000 mm"),
        ] {
            let face = MappedFace { shape, area: 2.0 };
            assert_eq!(described(&face, Lengths::new(Some(unit))).0, expected);
        }
    }

    #[test]
    fn long_numbers_are_split_in_threes() {
        let texts = [0, 98, 1593, 100_000, 2_929_152].map(grouped);
        assert_eq!(texts, ["0", "98", "1,593", "100,000", "2,929,152"]);
    }
}
