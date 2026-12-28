//! The gauge. At the point on the surface under the cursor, a line perpendicular to the surface
//! shows three things: the wall there and its thickness, the gap from the wall outwards to the
//! next solid, and the gap behind the wall, such as that of a hollow.
//!
//! A click keeps the gauge at that point, and it is measured again when the model changes. A
//! click outside the model removes it. On the face where a section cuts the model, the line lies
//! in the plane, across the wall that the cut shows.

use bevy::prelude::*;
use distill_core::Field;

use super::{Click, Frame, HOVER_COLOR, Labels, Measure, MeasureGizmos, Surface, Tool, View};
use crate::view::camera::pointer::ViewPointerTaken;

const WALL_COLOR: Color = Color::srgb(1.0, 0.55, 0.1);
const GAP_COLOR: Color = Color::srgb(0.2, 0.8, 1.0);

/// The place where the gauge is kept, in the space of the model's grid.
#[derive(Resource, Debug, Default)]
pub(super) struct Gauge {
    /// The model that it is on.
    model: Option<Entity>,
    /// The point, and the direction out of the wall in which it measures.
    kept: Option<(Vec3, Vec3)>,
    click: Click,
}

/// What the gauge finds along a line through a point. Each part is stored as its two ends.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Reading {
    /// The wall that the point is on or in.
    wall: Option<(Vec3, Vec3)>,
    /// The gap from the wall outwards to the next solid.
    outside: Option<(Vec3, Vec3)>,
    /// The gap from the far side of the wall to the next solid behind it.
    beyond: Option<(Vec3, Vec3)>,
}

/// Measures with the gauge under the cursor, keeps it there on a click, and draws it.
pub(super) fn measure(
    measure: Res<Measure>,
    mut gauge: ResMut<Gauge>,
    view: View,
    buttons: Res<ButtonInput<MouseButton>>,
    taken: Res<ViewPointerTaken>,
    mut gizmos: Gizmos<MeasureGizmos>,
    mut labels: ResMut<Labels>,
) {
    let gauge = gauge.as_mut();
    let on = measure.0 == Some(Tool::Gauge);
    let frame = view.frame().filter(|_| on);
    let model = frame.as_ref().map(|frame| frame.model);
    if !on || (model.is_some() && gauge.model != model) {
        *gauge = Gauge { model, ..default() };
    }
    let Some(frame) = frame else {
        return;
    };
    // The section's handles run first and may be using the pointer.
    let pointer_free = frame.over_view && !taken.0;
    let hovered = frame.under_cursor().filter(|_| pointer_free);
    let line = hovered
        .and_then(|surface| Some((surface.point, direction(&frame.field, surface, frame.kept)?)));

    if buttons.just_pressed(MouseButton::Left) && pointer_free {
        gauge.click.press(frame.cursor);
    }
    if gauge.click.clicked(&buttons, frame.cursor) {
        gauge.kept = line;
    }

    // Draw the gauge that is kept or, if there is none, the one under the cursor. If one is
    // kept, the point under the cursor is only marked.
    if let Some((point, out)) = gauge.kept.or(line) {
        let reading = read(&frame.field, point, out);
        draw(&frame, &mut gizmos, &mut labels, point, reading);
    }
    if gauge.kept.is_some()
        && let Some(surface) = hovered
    {
        frame.mark(&mut gizmos, surface.point, HOVER_COLOR);
    }
}

/// Draws the wall and the gaps of `reading`, and labels `point`, where it was measured, with
/// their lengths. The line is often seen end-on, because it is perpendicular to a surface that
/// faces the camera. All lengths are therefore in a single label, and not next to each part.
fn draw(
    frame: &Frame,
    gizmos: &mut Gizmos<MeasureGizmos>,
    labels: &mut Labels,
    point: Vec3,
    reading: Reading,
) {
    let parts = [
        (reading.wall, WALL_COLOR, "wall"),
        (reading.outside, GAP_COLOR, "gap out"),
        (reading.beyond, GAP_COLOR, "gap beyond"),
    ];
    let mut lines = Vec::new();
    for (part, color, name) in parts {
        let Some((a, b)) = part else {
            continue;
        };
        gizmos.line(frame.world(a), frame.world(b), color);
        frame.mark(gizmos, a, color);
        frame.mark(gizmos, b, color);
        lines.push(format!("{name} {}", frame.lengths.text(a.distance(b))));
    }
    if lines.is_empty() {
        // The gauge is kept at a place that the model has moved away from.
        frame.mark(gizmos, point, WALL_COLOR);
        lines.push("no wall here".to_string());
    }
    frame.label(labels, point, lines.join("\n"));
}

/// The direction out of the wall at `surface`, along which the gauge measures. On the model's
/// own surface, it is perpendicular to the surface. On a face cut by a section, it is the
/// field's slope projected onto the plane, so that the line crosses the wall that the cut shows.
/// `None` if there is no such direction.
fn direction(field: &Field, surface: Surface, kept: Option<(Vec3, Vec3)>) -> Option<Vec3> {
    let normal = field.normal(surface.point)?;
    match kept.filter(|_| surface.cut_face) {
        Some((_, cut)) => (normal - cut * normal.dot(cut)).try_normalize(),
        None => Some(normal),
    }
}

/// What the gauge finds along the line through `point` in the direction `out`, a unit vector
/// that points out of the wall that `point` is on or in.
fn read(field: &Field, point: Vec3, out: Vec3) -> Reading {
    // Start outside the grid and go back along the line, so that every crossing is found.
    let reach = field.grid.extent().length() * 2.0;
    let hits = field.ray(point + out * reach, -out);
    let tolerance = field.grid.voxel_size;
    // The wall's outer face is the last place where the line enters the solid, at the point or
    // just past it. Its inner face is where the line next leaves the solid.
    let Some(start) = hits
        .iter()
        .rposition(|hit| hit.entering && hit.distance <= reach + tolerance)
    else {
        return Reading::default();
    };
    let Some(end) = (start + 1..hits.len()).find(|&i| !hits[i].entering) else {
        return Reading::default();
    };
    // If the point is in the air behind the wall, it is not on any wall.
    if hits[end].distance < reach - tolerance {
        return Reading::default();
    }
    let outside = start
        .checked_sub(1)
        .map(|i| hits[i])
        .filter(|hit| !hit.entering)
        .map(|hit| (hit.point, hits[start].point));
    let beyond = hits
        .get(end + 1)
        .filter(|hit| hit.entering)
        .map(|hit| (hits[end].point, hit.point));
    Reading {
        wall: Some((hits[start].point, hits[end].point)),
        outside,
        beyond,
    }
}

#[cfg(test)]
mod tests {
    use super::super::view::tests::{shell, sphere};
    use super::*;

    fn length(segment: Option<(Vec3, Vec3)>) -> f32 {
        let (a, b) = segment.unwrap();
        a.distance(b)
    }

    #[test]
    fn a_solid_sphere_is_one_wall_across() {
        let (grid, values) = sphere();
        let field = Field::new(grid, &values).unwrap();
        let reading = read(&field, Vec3::X, Vec3::X);
        assert!((length(reading.wall) - 2.0).abs() < 0.01, "{reading:?}");
        assert_eq!((reading.outside, reading.beyond), (None, None));
    }

    #[test]
    fn a_shell_reads_its_wall_and_the_hollow_beyond() {
        let (grid, values) = shell(1.0, Some(0.75));
        let field = Field::new(grid, &values).unwrap();
        let reading = read(&field, Vec3::X, Vec3::X);
        assert!((length(reading.wall) - 0.25).abs() < 0.01, "{reading:?}");
        assert!((length(reading.beyond) - 1.5).abs() < 0.01, "{reading:?}");
        assert_eq!(reading.outside, None);
    }

    #[test]
    fn inside_a_shell_the_gap_out_is_the_hollow() {
        let (grid, values) = shell(1.0, Some(0.75));
        let field = Field::new(grid, &values).unwrap();
        // The point is on the inner side of the far wall, facing into the hollow.
        let reading = read(&field, Vec3::new(-0.75, 0.0, 0.0), Vec3::X);
        assert!((length(reading.wall) - 0.25).abs() < 0.01, "{reading:?}");
        assert!((length(reading.outside) - 1.5).abs() < 0.01, "{reading:?}");
        assert_eq!(reading.beyond, None);
    }

    #[test]
    fn a_point_in_the_air_reads_nothing() {
        let (grid, values) = sphere();
        let field = Field::new(grid, &values).unwrap();
        assert_eq!(read(&field, Vec3::X * 1.5, Vec3::X), Reading::default());
    }

    #[test]
    fn on_a_cut_face_the_line_lies_in_the_plane() {
        let (grid, values) = shell(1.0, Some(0.75));
        let field = Field::new(grid, &values).unwrap();
        // A cut through the centre, perpendicular to Z, at a point inside the wall.
        let surface = Surface {
            point: Vec3::new(0.0, 0.85, 0.0),
            cut_face: true,
        };
        let out = direction(&field, surface, Some((Vec3::ZERO, Vec3::Z))).unwrap();
        // The direction points out of the wall towards its closer face, which is that of the
        // hollow. The other direction would cross the wall as well.
        assert!(out.abs().abs_diff_eq(Vec3::Y, 0.02), "{out}");
        let reading = read(&field, surface.point, out);
        assert!((length(reading.wall) - 0.25).abs() < 0.01, "{reading:?}");
    }
}
