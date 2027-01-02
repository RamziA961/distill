//! Lets the user point at the faces of a solid. The one under the pointer is highlighted, and a click
//! selects it, so that the editor can say what it is.

use bevy::prelude::*;
use distill_core::{Raycaster, TriangleMesh};
use distill_solid::{FaceMap, MappedFace};

use super::drawing::{draw_over, triangles_over};
use crate::view::{
    camera::pointer::{Click, ViewPointer},
    mode::Mode,
};

/// The faces of the solid that is drawn, and which of them the user has chosen. It is on the entity that
/// has the drawing below it, so it is gone when that is.
#[derive(Component)]
pub struct SolidFaces {
    map: FaceMap,
    raycaster: Raycaster,
    chosen: Chosen,
}

/// The faces that stand out, as their positions in the map.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Chosen {
    pointed_at: Option<u32>,
    selected: Option<u32>,
}

impl SolidFaces {
    /// `map` has the faces of `mesh`.
    pub(super) async fn new(mesh: &TriangleMesh, map: FaceMap) -> Self {
        Self {
            map,
            raycaster: Raycaster::new(mesh).await,
            chosen: Chosen::default(),
        }
    }

    /// The face that the user has clicked.
    pub fn selected(&self) -> Option<&MappedFace> {
        self.map.faces.get(self.chosen.selected? as usize)
    }

    /// The face that `ray` meets first. `placement` is that of the mesh in the world.
    fn face_at(&self, ray: Ray3d, placement: &GlobalTransform) -> Option<u32> {
        let from_world = placement.affine().inverse();
        let origin = from_world.transform_point3(ray.origin);
        let direction = from_world.transform_vector3(*ray.direction);
        let triangle = self.raycaster.first(origin, direction)?;
        self.map.of_triangles[triangle as usize]
    }

    /// The corners of all triangles of `face`.
    fn corners(&self, face: u32) -> Vec<Vec3> {
        (self
            .raycaster
            .triangles()
            .iter()
            .zip(&self.map.of_triangles))
        .filter(|(_, of)| **of == Some(face))
        .flat_map(|(triangle, _)| [triangle.a, triangle.b, triangle.c])
        .collect()
    }
}

/// Finds the face under the pointer, and selects it on a click. A click next to the model or at a place
/// without a face selects nothing. So does leaving the mode.
pub(super) fn choose(
    mode: Res<Mode>,
    pointer: ViewPointer,
    buttons: Res<ButtonInput<MouseButton>>,
    mut click: Local<Click>,
    mut solids: Query<(&mut SolidFaces, &GlobalTransform)>,
) {
    let is_over = pointer.is_over_view();
    if is_over && buttons.just_pressed(MouseButton::Left) {
        click.press(pointer.cursor());
    }
    let is_click = click.clicked(&buttons, pointer.cursor());
    for (mut solid, placement) in &mut solids {
        let mut chosen = solid.chosen;
        if *mode != Mode::Solid {
            chosen = Chosen::default();
        } else if buttons.get_pressed().next().is_none() {
            // While the camera is dragged around, nothing changes.
            let cursor = pointer.cursor().filter(|_| is_over);
            let ray = cursor.and_then(|cursor| pointer.view().ray(cursor));
            chosen.pointed_at = ray.and_then(|ray| solid.face_at(ray, placement));
            if is_click {
                chosen.selected = chosen.pointed_at;
            }
        }
        if solid.chosen != chosen {
            solid.chosen = chosen;
        }
    }
}

/// The colour over a face that stands out.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub(super) struct Highlight {
    face: u32,
    because: Because,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Because {
    PointedAt,
    Selected,
}

impl Because {
    /// The colour, which lets the surface show through.
    fn color(self) -> LinearRgba {
        let opacity = match self {
            Self::PointedAt => 0.2,
            Self::Selected => 0.5,
        };
        LinearRgba::new(0.0, 0.5, 1.0, opacity)
    }
}

/// Draws the colour over the faces that the user has chosen. What stays the same is left alone.
pub(super) fn highlight(
    mut commands: Commands,
    solids: Query<(Entity, &SolidFaces), Changed<SolidFaces>>,
    highlights: Query<(Entity, &Highlight)>,
) {
    for (drawn, solid) in &solids {
        let Chosen {
            pointed_at,
            selected,
        } = solid.chosen;
        let pointed_at = pointed_at.filter(|_| pointed_at != selected);
        let wanted = [
            (pointed_at, Because::PointedAt),
            (selected, Because::Selected),
        ];
        let wanted = wanted.map(|(face, because)| {
            Some(Highlight {
                face: face?,
                because,
            })
        });
        for (entity, highlight) in &highlights {
            if !wanted.contains(&Some(*highlight)) {
                commands.entity(entity).despawn();
            }
        }
        for highlight in wanted.into_iter().flatten() {
            if highlights.iter().any(|(_, there)| *there == highlight) {
                continue;
            }
            let Some(triangles) = triangles_over(solid.corners(highlight.face)) else {
                continue;
            };
            commands.queue(move |world: &mut World| {
                draw_over(world, drawn, triangles, highlight.because.color()).insert(highlight);
            });
        }
    }
}
