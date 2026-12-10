//! The ruler: the point on the surface under the cursor is marked with its coordinates, a
//! click places a point there, and two points are joined by a line labelled with how far
//! apart they are. A drag still turns the camera; dragging an end moves it. Holding Shift
//! while placing or dragging an end keeps the line along the axis nearest it, so the ruler
//! measures straight along X, Y or Z.

use bevy::prelude::*;

use super::{Click, HOVER_COLOR, Labels, Measure, MeasureGizmos, Tool, View, number};
use crate::camera::systems::controls::ViewPointerTaken;

/// How near the cursor must come to an end to take it, in logical pixels.
const GRAB_PIXELS: f32 = 10.0;

const LINE_COLOR: Color = Color::srgb(1.0, 0.8, 0.1);

/// What the ruler has measured, in the model's grid space.
#[derive(Resource, Debug, Default)]
pub(super) struct Ruler {
    /// The model the points are on.
    model: Option<Entity>,
    /// The points placed: none, the first, or both ends.
    ends: Vec<Vec3>,
    /// The end being dragged.
    dragging: Option<usize>,
    click: Click,
}

/// Finds the point under the cursor, places and drags the ends, and draws the ruler.
#[allow(clippy::too_many_arguments)]
pub(super) fn measure(
    measure: Res<Measure>,
    mut ruler: ResMut<Ruler>,
    view: View,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut taken: ResMut<ViewPointerTaken>,
    mut gizmos: Gizmos<MeasureGizmos>,
    mut labels: ResMut<Labels>,
) {
    let ruler = ruler.as_mut();
    let on = measure.0 == Some(Tool::Ruler);
    let frame = view.frame().filter(|_| on);
    let model = frame.as_ref().map(|frame| frame.model);
    if !on || (model.is_some() && ruler.model != model) {
        *ruler = Ruler { model, ..default() };
    }
    let Some(frame) = frame else {
        return;
    };
    // The section's handles, which run first, have the pointer.
    let handles_have_it = taken.0;
    // An end being dragged follows the cursor wherever it is.
    let hovered = if ruler.dragging.is_some() {
        frame.surface_at_cursor()
    } else if handles_have_it {
        None
    } else {
        frame.under_cursor()
    };
    let surface = hovered.map(|surface| surface.point);
    // The end the one placed or moved is measured from.
    let anchor = match (ruler.dragging, &ruler.ends[..]) {
        (Some(end), [_, _]) => Some(ruler.ends[1 - end]),
        (None, [first]) => Some(*first),
        _ => None,
    };
    let locked = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let hovered = match (surface, anchor) {
        (Some(point), Some(anchor)) if locked => Some(along_axis(anchor, point)),
        _ => surface,
    };

    // The end under the cursor, the nearest if both are.
    let near_end = frame
        .cursor
        .filter(|_| frame.over_view && !handles_have_it)
        .and_then(|cursor| {
            ruler
                .ends
                .iter()
                .enumerate()
                .filter_map(|(i, &end)| Some((i, frame.on_screen(end)?.distance(cursor))))
                .filter(|&(_, distance)| distance <= GRAB_PIXELS)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        });

    if buttons.just_pressed(MouseButton::Left) && frame.over_view && !handles_have_it {
        ruler.dragging = near_end;
        ruler
            .click
            .press(frame.cursor.filter(|_| near_end.is_none()));
    }
    if let Some(end) = ruler.dragging {
        if let Some(hovered) = hovered {
            ruler.ends[end] = hovered;
        }
        if !buttons.pressed(MouseButton::Left) {
            ruler.dragging = None;
        }
    }
    if ruler.click.clicked(&buttons, frame.cursor)
        && let Some(hovered) = hovered
    {
        if ruler.ends.len() == 2 {
            ruler.ends.clear();
        }
        ruler.ends.push(hovered);
    }
    taken.0 |= near_end.is_some() || ruler.dragging.is_some();

    for &end in &ruler.ends {
        frame.mark(&mut gizmos, end, LINE_COLOR);
    }
    if let [first, second] = ruler.ends[..] {
        gizmos.line(frame.world(first), frame.world(second), LINE_COLOR);
        let apart = second - first;
        frame.label(
            &mut labels,
            (first + second) / 2.0,
            format!(
                "{}\nx {}  y {}  z {}",
                number(apart.length()),
                number(apart.x),
                number(apart.y),
                number(apart.z)
            ),
        );
    }
    // Locked to an axis, the point is off the surface: a thin line joins them.
    if let (Some(point), Some(on_surface)) = (hovered, surface)
        && point != on_surface
    {
        gizmos.line(frame.world(on_surface), frame.world(point), HOVER_COLOR);
    }
    if let Some(hovered) = hovered
        && ruler.dragging.is_none()
        && near_end.is_none()
    {
        frame.mark(&mut gizmos, hovered, HOVER_COLOR);
        // With one end placed, the line it would make and its length.
        let text = match anchor {
            Some(anchor) => {
                gizmos.line(frame.world(anchor), frame.world(hovered), HOVER_COLOR);
                let apart = hovered - anchor;
                format!(
                    "{}\nx {}  y {}  z {}",
                    number(apart.length()),
                    number(apart.x),
                    number(apart.y),
                    number(apart.z)
                )
            }
            None => format!(
                "x {}  y {}  z {}",
                number(hovered.x),
                number(hovered.y),
                number(hovered.z)
            ),
        };
        frame.label(&mut labels, hovered, text);
    }
    if let Some(end) = near_end {
        frame.mark(&mut gizmos, ruler.ends[end], HOVER_COLOR);
    }
}

/// `point` moved onto the line through `anchor` along the axis it is furthest along from
/// it, so the two are apart along that axis alone.
fn along_axis(anchor: Vec3, point: Vec3) -> Vec3 {
    let apart = point - anchor;
    let magnitudes = apart.abs();
    let axis = if magnitudes.x >= magnitudes.y && magnitudes.x >= magnitudes.z {
        Vec3::X
    } else if magnitudes.y >= magnitudes.z {
        Vec3::Y
    } else {
        Vec3::Z
    };
    anchor + axis * apart.dot(axis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locking_keeps_the_axis_the_point_is_furthest_along() {
        let anchor = Vec3::new(1.0, 2.0, 3.0);
        assert_eq!(
            along_axis(anchor, Vec3::new(1.5, 7.0, 2.0)),
            Vec3::new(1.0, 7.0, 3.0)
        );
        assert_eq!(
            along_axis(anchor, Vec3::new(-4.0, 2.5, 3.5)),
            Vec3::new(-4.0, 2.0, 3.0)
        );
        assert_eq!(
            along_axis(anchor, Vec3::new(1.0, 2.0, -1.0)),
            Vec3::new(1.0, 2.0, -1.0)
        );
    }
}
