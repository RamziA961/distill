//! Lets the user point at the faces of a solid. The one under the pointer is highlighted, and a click
//! selects it, so that the editor can say what it is.

use bevy::prelude::*;
use distill_core::{Raycaster, TriangleMesh};
use distill_solid::MappedFace;

use super::drawing::{OverlayMaterial, draw_over, triangles_over};
use crate::view::{
    camera::pointer::{Click, ViewPointer, ray_within},
    mode::Mode,
};

/// The faces of the solid that is drawn, and which of them the user has chosen. It is on the entity that
/// has the drawing below it, so it is gone when that is.
#[derive(Component)]
pub struct SolidFaces {
    faces: Vec<MappedFace>,
    /// The face that each triangle belongs to, if it has one.
    of_triangles: Vec<Option<u32>>,
    /// The triangles of each face, so that it can be drawn without looking through all of them.
    triangles: Vec<Vec<u32>>,
    raycaster: Raycaster,
    chosen: Chosen,
}

/// The faces that stand out, as their positions in [`SolidFaces::faces`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Chosen {
    pointed_at: Option<u32>,
    selected: Option<u32>,
}

impl Chosen {
    /// How each face that stands out is highlighted.
    fn highlights(self) -> Vec<Highlight> {
        let selected = self.selected.map(|face| Highlight {
            face,
            because: Because::Selected,
        });
        let pointed_at = self.pointed_at.filter(|_| self.pointed_at != self.selected);
        let pointed_at = pointed_at.map(|face| Highlight {
            face,
            because: Because::PointedAt,
        });
        selected.into_iter().chain(pointed_at).collect()
    }
}

impl SolidFaces {
    /// The `faces` of a solid that is drawn as `mesh`. `of_triangles` has the face that each triangle
    /// belongs to.
    pub(super) async fn new(
        mesh: &TriangleMesh,
        faces: Vec<MappedFace>,
        of_triangles: Vec<Option<u32>>,
    ) -> Self {
        let mut triangles = vec![Vec::new(); faces.len()];
        for (face, triangle) in of_triangles.iter().zip(0..) {
            if let Some(face) = face {
                triangles[*face as usize].push(triangle);
            }
        }
        Self {
            faces,
            of_triangles,
            triangles,
            raycaster: Raycaster::new(mesh).await,
            chosen: Chosen::default(),
        }
    }

    /// The face that the user has clicked.
    pub fn selected(&self) -> Option<&MappedFace> {
        self.faces.get(self.chosen.selected? as usize)
    }

    /// The face that `ray` meets first. `placement` is that of the mesh in the world.
    fn face_at(&self, ray: Ray3d, placement: &GlobalTransform) -> Option<u32> {
        let (origin, direction) = ray_within(ray, placement);
        let triangle = self.raycaster.first(origin, direction)?;
        self.of_triangles[triangle as usize]
    }

    /// The corners of all triangles of `face`.
    fn corners(&self, face: u32) -> Vec<Vec3> {
        (self.triangles[face as usize].iter())
            .map(|triangle| self.raycaster.triangles()[*triangle as usize])
            .flat_map(|triangle| [triangle.a, triangle.b, triangle.c])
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

/// Draws the colour over the faces that the user has chosen.
pub(super) fn highlight(
    mut commands: Commands,
    solids: Query<(Entity, &SolidFaces), Changed<SolidFaces>>,
    mut highlights: Query<(Entity, &mut Highlight, &MeshMaterial3d<OverlayMaterial>)>,
    mut materials: ResMut<Assets<OverlayMaterial>>,
) {
    for (drawn, solid) in &solids {
        let mut wanted = solid.chosen.highlights();
        for (entity, mut there, MeshMaterial3d(material)) in &mut highlights {
            let Some(at) = wanted.iter().position(|wanted| wanted.face == there.face) else {
                commands.entity(entity).despawn();
                continue;
            };
            // A face that is clicked was pointed at before, and only needs another colour.
            let wanted = wanted.swap_remove(at);
            if *there != wanted
                && let Some(mut material) = materials.get_mut(material)
            {
                material.color = wanted.because.color();
                *there = wanted;
            }
        }
        for highlight in wanted {
            let Some(triangles) = triangles_over(solid.corners(highlight.face)) else {
                continue;
            };
            commands.queue(move |world: &mut World| {
                // Something else can have removed the solid in the meantime, such as opening a file.
                if world.get_entity(drawn).is_ok() {
                    draw_over(world, drawn, triangles, highlight.because.color()).insert(highlight);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::tasks::block_on;
    use distill_solid::Shape;

    use super::*;

    /// The command that adds the highlight only runs after the one that removes the solid.
    #[test]
    fn a_highlight_never_outlives_its_solid() {
        let mesh = TriangleMesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            triangles: vec![[0, 1, 2]],
        };
        let face = MappedFace {
            shape: Shape::Flat,
            area: 0.5,
        };
        for is_removed in [false, true] {
            let mut solid = block_on(SolidFaces::new(&mesh, vec![face], vec![Some(0)]));
            solid.chosen.pointed_at = Some(0);
            let mut world = World::new();
            world.init_resource::<Assets<Mesh>>();
            world.init_resource::<Assets<OverlayMaterial>>();
            let drawn = world.spawn(solid).id();
            let remove = move |mut commands: Commands| {
                if is_removed {
                    commands.entity(drawn).despawn();
                }
            };
            let mut schedule = Schedule::default();
            schedule.add_systems((remove, highlight).chain_ignore_deferred());
            schedule.run(&mut world);
            let drawn = world.query::<&Highlight>().iter(&world).count();
            assert_eq!(drawn, usize::from(!is_removed));
        }
    }
}
