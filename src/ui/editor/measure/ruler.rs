//! The ruler. The point on the surface under the cursor is marked and shown with its
//! coordinates. A click places a point there. Two points are joined by a line that is labelled
//! with the distance between them.
//!
//! A drag still turns the camera, but dragging an end of the ruler moves that end. Holding Shift
//! while placing or dragging an end keeps the line along the nearest axis, so that the ruler
//! measures straight along X, Y or Z.

use bevy::prelude::*;

use super::{
    Click, Frame, HOVER_COLOR, Labels, Lengths, Measure, MeasureGizmos, Tool, View, number,
};
use crate::view::camera::pointer::ViewPointerTaken;

/// How close the cursor must be to an end to grab it, in logical pixels.
const GRAB_PIXELS: f32 = 10.0;

const LINE_COLOR: Color = Color::srgb(1.0, 0.8, 0.1);

/// What the ruler has measured, in the space of the model's grid.
#[derive(Resource, Debug, Default)]
pub(super) struct Ruler {
    /// The model that the points are on.
    model: Option<Entity>,
    /// The points that have been placed: none, the first one, or both.
    ends: Vec<Vec3>,
    /// The end that is being dragged.
    dragging: Option<usize>,
    click: Click,
}

/// What the cursor points at in this frame, in the space of the model's grid.
#[derive(Clone, Copy, Debug, Default)]
struct Pointed {
    /// The point on the surface under the cursor.
    surface: Option<Vec3>,
    /// The point to which an end would go. This is the point on the surface or, if the line is
    /// locked to an axis, a point along that axis from `anchor`.
    point: Option<Vec3>,
    /// The other end, from which the one that is being placed or moved is measured.
    anchor: Option<Vec3>,
    /// The end under the cursor.
    end: Option<usize>,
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
    let locked = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    // The section's handles run first and may be using the pointer.
    let pointed = ruler.pointed(&frame, locked, !taken.0);
    ruler.edit(&frame, pointed, &buttons, !taken.0);
    taken.0 |= pointed.end.is_some() || ruler.dragging.is_some();
    ruler.draw(&frame, pointed, &mut gizmos, &mut labels);
}

impl Ruler {
    /// What the cursor points at. If `locked` is set, the line is kept along an axis. If the
    /// pointer is not `free`, only an end that is being dragged counts.
    fn pointed(&self, frame: &Frame, locked: bool, free: bool) -> Pointed {
        let surface = if self.dragging.is_some() {
            // An end that is being dragged follows the cursor anywhere.
            frame.surface_at_cursor()
        } else {
            frame.under_cursor().filter(|_| free)
        };
        let surface = surface.map(|surface| surface.point);
        let anchor = match (self.dragging, &self.ends[..]) {
            (Some(end), [_, _]) => Some(self.ends[1 - end]),
            (None, [first]) => Some(*first),
            _ => None,
        };
        Pointed {
            surface,
            point: match (surface, anchor) {
                (Some(point), Some(anchor)) if locked => Some(along_axis(anchor, point)),
                _ => surface,
            },
            anchor,
            end: frame
                .cursor
                .filter(|_| frame.over_view && free)
                .and_then(|cursor| self.end_near(frame, cursor)),
        }
    }

    /// The end near `cursor`, or the closer one if both are.
    fn end_near(&self, frame: &Frame, cursor: Vec2) -> Option<usize> {
        self.ends
            .iter()
            .enumerate()
            .filter_map(|(i, &end)| Some((i, frame.on_screen(end)?.distance(cursor))))
            .filter(|&(_, distance)| distance <= GRAB_PIXELS)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    /// Places an end on a click, and moves an end that is being dragged. Neither can start
    /// unless the pointer is `free`.
    fn edit(
        &mut self,
        frame: &Frame,
        pointed: Pointed,
        buttons: &ButtonInput<MouseButton>,
        free: bool,
    ) {
        if buttons.just_pressed(MouseButton::Left) && frame.over_view && free {
            self.dragging = pointed.end;
            self.click
                .press(frame.cursor.filter(|_| pointed.end.is_none()));
        }
        if let Some(end) = self.dragging {
            if let Some(point) = pointed.point {
                self.ends[end] = point;
            }
            if !buttons.pressed(MouseButton::Left) {
                self.dragging = None;
            }
        }
        if self.click.clicked(buttons, frame.cursor)
            && let Some(point) = pointed.point
        {
            if self.ends.len() == 2 {
                self.ends.clear();
            }
            self.ends.push(point);
        }
    }

    fn draw(
        &self,
        frame: &Frame,
        pointed: Pointed,
        gizmos: &mut Gizmos<MeasureGizmos>,
        labels: &mut Labels,
    ) {
        for &end in &self.ends {
            frame.mark(gizmos, end, LINE_COLOR);
        }
        if let [first, second] = self.ends[..] {
            gizmos.line(frame.world(first), frame.world(second), LINE_COLOR);
            frame.label(
                labels,
                (first + second) / 2.0,
                apart(first, second, frame.lengths),
            );
        }
        if let Some(point) = pointed.point {
            // If the line is locked to an axis, the point is not on the surface. A thin line
            // joins the two.
            if let Some(surface) = pointed.surface.filter(|surface| *surface != point) {
                gizmos.line(frame.world(surface), frame.world(point), HOVER_COLOR);
            }
            if self.dragging.is_none() && pointed.end.is_none() {
                frame.mark(gizmos, point, HOVER_COLOR);
                // If one end has been placed, show the line that a click would make, and its
                // length.
                let text = match pointed.anchor {
                    Some(anchor) => {
                        gizmos.line(frame.world(anchor), frame.world(point), HOVER_COLOR);
                        apart(anchor, point, frame.lengths)
                    }
                    None => coordinates(point),
                };
                frame.label(labels, point, text);
            }
        }
        if let Some(end) = pointed.end {
            frame.mark(gizmos, self.ends[end], HOVER_COLOR);
        }
    }
}

/// The distance from `from` to `to`, straight and along each axis.
fn apart(from: Vec3, to: Vec3, lengths: Lengths) -> String {
    let apart = to - from;
    let along = coordinates(apart.map(|along| lengths.shown(along)));
    format!("{}\n{along}", lengths.text(apart.length()))
}

/// The numbers of `of`. For a place, these are in model units, as steps use them.
fn coordinates(of: Vec3) -> String {
    format!("x {}  y {}  z {}", number(of.x), number(of.y), number(of.z))
}

/// `point`, moved so that it only differs from `anchor` along one axis. This is the axis along
/// which the two are furthest apart.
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
