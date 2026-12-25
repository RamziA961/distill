//! The view cube in the 3D view's top right corner: it turns as the camera does, showing
//! which way the model is seen. Clicking one of its sides, edges or corners looks from there,
//! dragging it turns the camera, and the arrows around it turn it an eighth of the way round.

use std::f32::consts::FRAC_PI_4;

use bevy::prelude::*;
use bevy_egui::egui;

use super::{icon::Icon, toolbar::MARGIN};
use crate::{camera::turn::Turn, keymap::Action};

/// Half the cube's side, in logical pixels.
const HALF: f32 = 27.0;

/// Half the side of the square the cube turns in, which the arrows are around.
const ROOM: f32 = 56.0;

/// How long and wide the arrows are.
const ARROW: egui::Vec2 = egui::vec2(9.0, 16.0);

/// How far across a side its middle reaches, as a share of the side: past it are the edges
/// and corners.
const MIDDLE: f32 = 0.62;

/// How far a drag turns the camera, in radians per logical pixel: about as the cube's front
/// follows the cursor.
const DRAG: f32 = 1.0 / (HALF * 1.6);

/// A side of the cube.
struct Side {
    name: &'static str,
    /// The way it faces.
    out: Vec3,
    /// The way its name reads, and the way that is up for it.
    right: Vec3,
    up: Vec3,
}

const SIDES: [Side; 6] = [
    Side::new("Front", Vec3::Z, Vec3::X, Vec3::Y),
    Side::new("Back", Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
    Side::new("Right", Vec3::X, Vec3::NEG_Z, Vec3::Y),
    Side::new("Left", Vec3::NEG_X, Vec3::Z, Vec3::Y),
    Side::new("Top", Vec3::Y, Vec3::X, Vec3::NEG_Z),
    Side::new("Bottom", Vec3::NEG_Y, Vec3::X, Vec3::Z),
];

/// The model's axes, drawn along the cube's edges from its left, bottom, back corner.
const AXES: [(&str, Vec3, egui::Color32); 3] = [
    ("X", Vec3::X, egui::Color32::from_rgb(225, 80, 80)),
    ("Y", Vec3::Y, egui::Color32::from_rgb(110, 190, 90)),
    ("Z", Vec3::Z, egui::Color32::from_rgb(90, 140, 240)),
];

/// How far past the cube an axis goes, and its letter is, in halves of the cube's side.
const AXIS_END: f32 = 1.2;
const AXIS_LETTER: f32 = 1.42;

impl Side {
    const fn new(name: &'static str, out: Vec3, right: Vec3, up: Vec3) -> Self {
        Self {
            name,
            out,
            right,
            up,
        }
    }

    /// The point `across` and `along` it from its middle, each from -1 to 1.
    fn point(&self, across: f32, along: f32) -> Vec3 {
        self.out + self.right * across + self.up * along
    }
}

/// The cube as it is seen, its middle at `center` on the window. There is no perspective, so
/// a side looked at square on hides the rest.
#[derive(Clone, Copy)]
struct Seen {
    center: egui::Pos2,
    /// Turns the world as the camera sees it: X right, Y up and Z towards it.
    camera_from_world: Quat,
}

impl Seen {
    /// Where `point` of the cube, whose sides are at 1 and -1, is on the window.
    fn on_window(&self, point: Vec3) -> egui::Pos2 {
        let seen = self.camera_from_world * point * HALF;
        self.center + egui::vec2(seen.x, -seen.y)
    }

    /// How squarely the camera sees what faces `way`: 1 straight on, none if not above 0.
    fn facing(&self, way: Vec3) -> f32 {
        (self.camera_from_world * way).z
    }

    fn sides(&self) -> impl Iterator<Item = &'static Side> {
        let seen = *self;
        SIDES
            .iter()
            .filter(move |side| seen.facing(side.out) > 1e-3)
    }

    /// The part of the cube under `cursor`, as the way out to it: a side's middle, or an
    /// edge or corner where sides meet.
    fn part_at(&self, cursor: egui::Pos2) -> Option<IVec3> {
        self.sides().find_map(|side| {
            let middle = self.on_window(side.out);
            let across = self.on_window(side.point(1.0, 0.0)) - middle;
            let along = self.on_window(side.point(0.0, 1.0)) - middle;
            let to = cursor - middle;
            let cross = |a: egui::Vec2, b: egui::Vec2| a.x * b.y - a.y * b.x;
            let area = cross(across, along);
            let at = Vec2::new(cross(to, along), cross(across, to)) / area;
            let past = |at: f32| if at.abs() > MIDDLE { at.signum() } else { 0.0 };
            (at.abs().max_element() <= 1.0)
                .then(|| side.point(past(at.x), past(at.y)).round().as_ivec3())
        })
    }
}

/// Draws the cube in the top right corner of `view`, below the `toolbar` if that is in the
/// way, for a camera turned by `rotation`, and the camera's menu under it.
pub(super) fn draw_view_cube(
    ctx: &egui::Context,
    view: egui::Rect,
    toolbar: egui::Rect,
    rotation: Quat,
    turns: &mut MessageWriter<Turn>,
    requests: &mut MessageWriter<Action>,
) {
    let corner = view.right_top() + egui::vec2(-MARGIN, MARGIN);
    let size = egui::Vec2::splat(2.0 * (ROOM + ARROW.x));
    let place = egui::Rect::from_min_max(corner - egui::vec2(size.x, 0.0), corner);
    let down = if place.left() < toolbar.right() + MARGIN {
        toolbar.bottom() + MARGIN - corner.y
    } else {
        0.0
    };
    egui::Area::new(egui::Id::new("view cube"))
        .pivot(egui::Align2::RIGHT_TOP)
        .fixed_pos(corner + egui::vec2(0.0, down))
        .show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                let sense = egui::Sense::hover();
                let (rect, _) = ui.allocate_exact_size(size, sense);
                if let Some(turn) = arrows(ui, rect) {
                    turns.write(turn);
                }
                if let Some(turn) = cube(ui, rect.center(), rotation) {
                    turns.write(turn);
                }
                camera_menu(ui, requests);
            });
        });
}

/// Draws the cube around `center`, and gives how it is clicked or dragged to turn.
fn cube(ui: &mut egui::Ui, center: egui::Pos2, rotation: Quat) -> Option<Turn> {
    let seen = Seen {
        center,
        camera_from_world: rotation.inverse(),
    };
    let around = egui::Rect::from_center_size(center, egui::Vec2::splat(2.0 * ROOM));
    let response = ui.interact(around, ui.id().with("cube"), egui::Sense::click_and_drag());
    let part = (response.hover_pos()).and_then(|cursor| seen.part_at(cursor));
    paint(ui, &seen, part.filter(|_| !response.dragged()));

    if response.dragged() {
        let moved = response.drag_delta();
        let turned = Vec2::new(moved.x, moved.y) * -DRAG;
        return (turned != Vec2::ZERO).then_some(Turn::By(turned));
    }
    let clicked = response.clicked().then_some(part).flatten();
    clicked.map(|part| Turn::From(part.as_vec3()))
}

/// Draws the cube's sides towards the camera, with the `marked` part of them lit up, and the
/// model's axes.
fn paint(ui: &egui::Ui, seen: &Seen, marked: Option<IVec3>) {
    let painter = ui.painter();
    let visuals = ui.visuals();
    // An axis lies along two sides: it is in front of the cube where either is seen.
    let in_front = |axis: Vec3| {
        let sides = AXES.iter().map(|(_, other, _)| *other);
        (sides.filter(|other| *other != axis)).any(|other| seen.facing(-other) > 1e-3)
    };
    for (letter, axis, color) in AXES.into_iter().filter(|(_, axis, _)| !in_front(*axis)) {
        paint_axis(ui, seen, letter, axis, color);
    }
    for side in seen.sides() {
        let quad = |from: Vec2, to: Vec2| {
            let corners = [
                (from.x, from.y),
                (to.x, from.y),
                (to.x, to.y),
                (from.x, to.y),
            ];
            corners
                .map(|(across, along)| seen.on_window(side.point(across, along)))
                .to_vec()
        };
        // Lighter the more squarely it is seen, so the sides tell apart.
        let light = 0.45 + 0.55 * seen.facing(side.out);
        let fill = visuals
            .widgets
            .inactive
            .bg_fill
            .lerp_to_gamma(egui::Color32::GRAY, 0.35);
        let fill = egui::Color32::BLACK.lerp_to_gamma(fill, light);
        let edge = egui::Stroke::new(1.0, visuals.window_stroke.color);
        let all = quad(Vec2::NEG_ONE, Vec2::ONE);
        painter.add(egui::Shape::convex_polygon(all, fill, edge));
        if let Some(part) = marked.and_then(|part| part_of(side, part)) {
            let (from, to) = (part.map(|at| span(at).0), part.map(|at| span(at).1));
            let lit = visuals.selection.bg_fill.gamma_multiply(0.9);
            let shape = quad(from, to);
            painter.add(egui::Shape::convex_polygon(shape, lit, egui::Stroke::NONE));
        }
        paint_name(ui, seen, side);
    }
    for (letter, axis, color) in AXES.into_iter().filter(|(_, axis, _)| in_front(*axis)) {
        paint_axis(ui, seen, letter, axis, color);
    }
}

/// Where on `side` the `part` of the cube is, across and along it, each -1, 0 or 1; `None`
/// if it is not on it.
fn part_of(side: &Side, part: IVec3) -> Option<Vec2> {
    let part = part.as_vec3();
    (part.dot(side.out) == 1.0).then(|| Vec2::new(part.dot(side.right), part.dot(side.up)))
}

/// What the middle of a side, or its edge at -1 or 1, covers of it.
fn span(at: f32) -> (f32, f32) {
    if at == 0.0 {
        (-MIDDLE, MIDDLE)
    } else {
        (at.min(at * MIDDLE), at.max(at * MIDDLE))
    }
}

fn paint_axis(ui: &egui::Ui, seen: &Seen, letter: &str, axis: Vec3, color: egui::Color32) {
    let at = |along: f32| seen.on_window(Vec3::NEG_ONE + axis * (1.0 + along));
    let painter = ui.painter();
    painter.line_segment([at(-1.0), at(AXIS_END)], egui::Stroke::new(2.0, color));
    // Pointing at the camera, its letter would be over the cube.
    if seen.facing(axis) < 0.95 {
        let font = egui::TextStyle::Small.resolve(ui.style());
        painter.text(
            at(AXIS_LETTER),
            egui::Align2::CENTER_CENTER,
            letter,
            font,
            color,
        );
    }
}

/// Writes the name of `side` on it, slanting as it does.
fn paint_name(ui: &egui::Ui, seen: &Seen, side: &Side) {
    /// The size it is laid out in, a little larger than it is drawn, to stay sharp when it
    /// slants.
    const LAID_OUT: f32 = 17.0;
    const DRAWN: f32 = 14.0;
    let color = ui.visuals().strong_text_color();
    let (galley, texture) = ui.fonts_mut(|fonts| {
        let font = egui::FontId::proportional(LAID_OUT);
        let galley = fonts.layout_no_wrap(side.name.to_string(), font, color);
        (galley, fonts.font_image_size())
    });
    let middle = galley.rect.center();
    let scale = DRAWN / LAID_OUT / HALF;
    for row in &galley.rows {
        let mut mesh = row.visuals.mesh.clone();
        for vertex in &mut mesh.vertices {
            let from_middle = (vertex.pos + row.pos.to_vec2() - middle) * scale;
            vertex.pos = seen.on_window(side.point(from_middle.x, -from_middle.y));
            // The letters' places in the font's texture are in its pixels.
            vertex.uv.x /= texture[0] as f32;
            vertex.uv.y /= texture[1] as f32;
        }
        ui.painter().add(egui::Shape::mesh(mesh));
    }
}

/// An arrow on each side of `rect`, and the turn the one clicked takes.
fn arrows(ui: &mut egui::Ui, rect: egui::Rect) -> Option<Turn> {
    let mut turn = None;
    for (way, by) in [
        (egui::vec2(-1.0, 0.0), Vec2::new(-FRAC_PI_4, 0.0)),
        (egui::vec2(1.0, 0.0), Vec2::new(FRAC_PI_4, 0.0)),
        // Looking from higher up is a lower pitch.
        (egui::vec2(0.0, -1.0), Vec2::new(0.0, -FRAC_PI_4)),
        (egui::vec2(0.0, 1.0), Vec2::new(0.0, FRAC_PI_4)),
    ] {
        let base = rect.center() + way * ROOM;
        let half = way.rot90() * (ARROW.y / 2.0);
        let points = vec![base + way * ARROW.x, base + half, base - half];
        let button = egui::Rect::from_points(&points).expand(3.0);
        let id = ui.id().with(("arrow", way.x as i8, way.y as i8));
        let response = ui.interact(button, id, egui::Sense::click());
        let color = ui.style().interact(&response).fg_stroke.color;
        let shape = egui::Shape::convex_polygon(points, color, egui::Stroke::NONE);
        ui.painter().add(shape);
        if response.clicked() {
            turn = Some(Turn::Step(by));
        }
    }
    turn
}

/// A menu of the camera's views, each with its key.
fn camera_menu(ui: &mut egui::Ui, requests: &mut MessageWriter<Action>) {
    ui.menu_button(Icon::Camera.large(), |ui| {
        for action in [
            Action::FrameAll,
            Action::ViewFront,
            Action::ViewSide,
            Action::ViewTop,
        ] {
            let button =
                egui::Button::new(action.name()).shortcut_text(action.keys().unwrap_or_default());
            if ui.add(button).clicked() {
                requests.write(action);
            }
        }
    })
    .response
    .on_hover_text("Camera");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::orbit::OrbitCamera;

    fn seen_from(way: Vec3) -> Seen {
        let rotation = OrbitCamera::looking_from(way, Vec3::ZERO).rotation();
        Seen {
            center: egui::pos2(100.0, 100.0),
            camera_from_world: rotation.inverse(),
        }
    }

    /// Whatever part is in the middle of the cube is what the camera already looks from.
    #[test]
    fn the_part_facing_the_camera_is_in_the_middle() {
        for part in [
            IVec3::Z,
            IVec3::NEG_X,
            IVec3::new(1, 0, 1),
            IVec3::new(-1, 1, 1),
            IVec3::new(1, -1, -1),
        ] {
            // Slightly off, as an edge seen square on is on the line between two sides.
            let seen = seen_from(part.as_vec3() + Vec3::new(0.01, 0.02, 0.015));
            assert_eq!(seen.part_at(seen.center), Some(part));
        }
    }

    #[test]
    fn a_side_is_divided_into_its_middle_edges_and_corners() {
        let seen = seen_from(Vec3::Z);
        let at = |x: f32, y: f32| seen.part_at(seen.center + egui::vec2(x, y) * HALF);
        assert_eq!(at(0.4, 0.4), Some(IVec3::Z));
        assert_eq!(at(0.9, 0.0), Some(IVec3::new(1, 0, 1)), "right");
        assert_eq!(at(0.0, -0.9), Some(IVec3::new(0, 1, 1)), "up the window");
        assert_eq!(at(-0.9, 0.9), Some(IVec3::new(-1, -1, 1)));
        assert_eq!(at(1.2, 0.0), None, "off the cube");
    }

    /// Each side's name reads left to right and upright from outside.
    #[test]
    fn names_are_not_mirrored() {
        for side in &SIDES {
            assert_eq!(side.right.cross(side.up), side.out, "{}", side.name);
        }
    }

    /// The turns the cube, seen from the front, asks for as `events` come in a frame each.
    fn turns(events: impl IntoIterator<Item = egui::Event>) -> Vec<Turn> {
        let ctx = egui::Context::default();
        let mut turns = Vec::new();
        for event in events {
            let input = egui::RawInput {
                events: vec![event],
                ..default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                turns.extend(cube(ui, egui::pos2(100.0, 100.0), Quat::IDENTITY));
            });
            // Nothing draws the frame, so its font textures are never uploaded.
            output.textures_delta.clear();
        }
        turns
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: default(),
        }
    }

    #[test]
    fn a_click_looks_from_the_part_under_it() {
        let edge = egui::pos2(100.0 + 0.9 * HALF, 100.0);
        let moved = egui::Event::PointerMoved(edge);
        let clicked = turns([
            moved.clone(),
            moved,
            button(edge, true),
            button(edge, false),
        ]);
        assert_eq!(clicked, [Turn::From(Vec3::new(1.0, 0.0, 1.0))]);
    }

    /// Dragged right, the cube's front goes right, as the camera goes round to the left.
    #[test]
    fn a_drag_turns_the_camera_and_does_not_click() {
        let (from, to) = (egui::pos2(100.0, 100.0), egui::pos2(130.0, 100.0));
        let moved = egui::Event::PointerMoved;
        let dragged = turns([
            moved(from),
            moved(from),
            button(from, true),
            moved(to),
            button(to, false),
        ]);
        let [Turn::By(turned)] = dragged[..] else {
            panic!("{dragged:?}");
        };
        assert!(turned.x < 0.0 && turned.y == 0.0);
    }

    /// Each part marked is where the cursor finds it, on every side it is on.
    #[test]
    fn a_marked_part_is_the_one_under_the_cursor() {
        let seen = seen_from(Vec3::new(1.0, 0.8, 1.2));
        for side in seen.sides() {
            for (across, along) in [(0, 0), (1, 0), (0, -1), (-1, 1)] {
                let (across, along) = (across as f32, along as f32);
                let middle = |at| (span(at).0 + span(at).1) / 2.0;
                let cursor = seen.on_window(side.point(middle(across), middle(along)));
                let part = seen.part_at(cursor).unwrap();
                assert_eq!(part_of(side, part), Some(Vec2::new(across, along)));
            }
        }
    }
}
