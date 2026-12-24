//! The ruler: the point on the surface under the cursor is marked with its coordinates, a
//! click places a point there, and two points are joined by a line labelled with how far
//! apart they are. A drag still turns the camera; dragging an end moves it. Holding Shift
//! while placing or dragging an end keeps the line along the axis nearest it, so the ruler
//! measures straight along X, Y or Z.

use bevy::prelude::*;

use super::{Click, Frame, HOVER_COLOR, Labels, Measure, MeasureGizmos, Tool, View, number};
use crate::camera::pointer::ViewPointerTaken;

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

/// What the cursor is at this frame, in the model's grid space.
#[derive(Clone, Copy, Debug, Default)]
struct Pointed {
    /// The point on the surface under it.
    surface: Option<Vec3>,
    /// The point an end would go to: that one, or, locked to an axis, along the axis from
    /// `anchor`.
    point: Option<Vec3>,
    /// The end the one placed or moved is measured from.
    anchor: Option<Vec3>,
    /// The end under it.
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
    // The section's handles, which run first, may have the pointer.
    let pointed = ruler.pointed(&frame, locked, !taken.0);
    ruler.edit(&frame, pointed, &buttons, !taken.0);
    taken.0 |= pointed.end.is_some() || ruler.dragging.is_some();
    ruler.draw(&frame, pointed, &mut gizmos, &mut labels);
}

impl Ruler {
    /// What the cursor is at, with the line kept along an axis if `locked`; only an end
    /// being dragged unless the pointer is `free`.
    fn pointed(&self, frame: &Frame, locked: bool, free: bool) -> Pointed {
        let surface = if self.dragging.is_some() {
            // An end being dragged follows the cursor wherever it is.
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

    /// The end near `cursor`, the nearest if both are.
    fn end_near(&self, frame: &Frame, cursor: Vec2) -> Option<usize> {
        self.ends
            .iter()
            .enumerate()
            .filter_map(|(i, &end)| Some((i, frame.on_screen(end)?.distance(cursor))))
            .filter(|&(_, distance)| distance <= GRAB_PIXELS)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    /// Places an end on a click, and moves the one being dragged. A press starts either
    /// only while the pointer is `free`.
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
            frame.label(labels, (first + second) / 2.0, apart(first, second));
        }
        if let Some(point) = pointed.point {
            // Locked to an axis, the point is off the surface: a thin line joins them.
            if let Some(surface) = pointed.surface.filter(|surface| *surface != point) {
                gizmos.line(frame.world(surface), frame.world(point), HOVER_COLOR);
            }
            if self.dragging.is_none() && pointed.end.is_none() {
                frame.mark(gizmos, point, HOVER_COLOR);
                // With one end placed, the line it would make and its length.
                let text = match pointed.anchor {
                    Some(anchor) => {
                        gizmos.line(frame.world(anchor), frame.world(point), HOVER_COLOR);
                        apart(anchor, point)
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

/// How far `to` is from `from`, straight and along each axis.
fn apart(from: Vec3, to: Vec3) -> String {
    let apart = to - from;
    format!("{}\n{}", number(apart.length()), coordinates(apart))
}

fn coordinates(of: Vec3) -> String {
    format!("x {}  y {}  z {}", number(of.x), number(of.y), number(of.z))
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
