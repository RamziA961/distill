//! The gauge: at the point on the surface under the cursor, a line square to the surface
//! shows the wall there with its thickness, the gap from it out to the next solid, and the
//! gap beyond the wall, such as a hollow's. A click keeps it there, read again as the model
//! changes; a click off the model takes it away. On a section's cut face the line lies in
//! the plane, across the wall the cut shows.

use bevy::prelude::*;
use distill_core::Field;

use super::{
    Click, Frame, HOVER_COLOR, Labels, Measure, MeasureGizmos, Surface, Tool, View, number,
};
use crate::camera::systems::controls::ViewPointerTaken;

const WALL_COLOR: Color = Color::srgb(1.0, 0.55, 0.1);
const GAP_COLOR: Color = Color::srgb(0.2, 0.8, 1.0);

/// Where the gauge is kept, in the model's grid space.
#[derive(Resource, Debug, Default)]
pub(super) struct Gauge {
    /// The model it is on.
    model: Option<Entity>,
    /// The point and the direction out of the wall it reads along.
    kept: Option<(Vec3, Vec3)>,
    click: Click,
}

/// What the gauge reads along a line through a point, each as its two ends.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Reading {
    /// The wall the point is on or in.
    wall: Option<(Vec3, Vec3)>,
    /// The gap from the wall out to the next solid.
    outside: Option<(Vec3, Vec3)>,
    /// The gap from the wall's far side to the next solid beyond it.
    beyond: Option<(Vec3, Vec3)>,
}

/// Reads the gauge under the cursor, keeps it on a click, and draws it.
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
    // The section's handles, which run first, may have the pointer.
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

    // The gauge kept, else the one under the cursor; with one kept, the cursor's point is
    // only marked.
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

/// Draws `reading`'s wall and gaps, and labels `point`, where it was read, with their
/// lengths. The line is often seen end on, square to the surface facing the camera, so the
/// lengths are in one label rather than beside each part.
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
        lines.push(format!("{name} {}", number(a.distance(b))));
    }
    if lines.is_empty() {
        // Kept where the model has since moved away.
        frame.mark(gizmos, point, WALL_COLOR);
        lines.push("no wall here".to_string());
    }
    frame.label(labels, point, lines.join("\n"));
}

/// The direction out of the wall at `surface`, which the gauge reads along: square to the
/// model's surface; on a cut face, the field's slope laid into the plane, so the line
/// crosses the wall the cut shows. `None` where that has no direction.
fn direction(field: &Field, surface: Surface, kept: Option<(Vec3, Vec3)>) -> Option<Vec3> {
    let normal = field.normal(surface.point)?;
    match kept.filter(|_| surface.cut_face) {
        Some((_, cut)) => (normal - cut * normal.dot(cut)).try_normalize(),
        None => Some(normal),
    }
}

/// What the gauge reads along the line through `point` along `out`, a unit vector out of
/// the wall `point` is on or in.
fn read(field: &Field, point: Vec3, out: Vec3) -> Reading {
    // From beyond the grid, back in along the line, so every crossing on it is found.
    let reach = field.grid.extent().length() * 2.0;
    let hits = field.ray(point + out * reach, -out);
    let tolerance = field.grid.voxel_size;
    // The wall's outer face: the last place the line enters the solid at or just past the
    // point; and its inner face, where it next leaves.
    let Some(start) = hits
        .iter()
        .rposition(|hit| hit.entering && hit.distance <= reach + tolerance)
    else {
        return Reading::default();
    };
    let Some(end) = (start + 1..hits.len()).find(|&i| !hits[i].entering) else {
        return Reading::default();
    };
    // A point in the air, past the wall, is on no wall.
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
    use super::super::tests::{shell, sphere};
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
        // On the hollow's side of the far wall, facing into the hollow.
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
        // A cut through the centre square to Z, at a point inside the wall.
        let surface = Surface {
            point: Vec3::new(0.0, 0.85, 0.0),
            cut_face: true,
        };
        let out = direction(&field, surface, Some((Vec3::ZERO, Vec3::Z))).unwrap();
        // Out of the wall towards its nearer face, the hollow's; either way crosses it.
        assert!(out.abs().abs_diff_eq(Vec3::Y, 0.02), "{out}");
        let reading = read(&field, surface.point, out);
        assert!((length(reading.wall) - 0.25).abs() < 0.01, "{reading:?}");
    }
}
