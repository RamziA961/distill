//! The ruler: the point on the surface under the cursor is marked with its coordinates, a
//! click places a point there, and two points are joined by a line labelled with how far
//! apart they are. A drag still turns the camera; dragging an end moves it.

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
pub(super) fn measure(
    measure: Res<Measure>,
    mut ruler: ResMut<Ruler>,
    view: View,
    buttons: Res<ButtonInput<MouseButton>>,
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
    let hovered = hovered.map(|surface| surface.point);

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
    if let Some(hovered) = hovered
        && ruler.dragging.is_none()
    {
        let color = if near_end.is_some() {
            LINE_COLOR
        } else {
            HOVER_COLOR
        };
        frame.mark(&mut gizmos, hovered, color);
        frame.label(
            &mut labels,
            hovered,
            format!(
                "x {}  y {}  z {}",
                number(hovered.x),
                number(hovered.y),
                number(hovered.z)
            ),
        );
    }
}
