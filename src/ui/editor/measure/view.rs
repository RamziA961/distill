//! What the measuring tools see and draw: the surface under the cursor, and the tools' marks and
//! labels.

use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_egui::{EguiContexts, egui};
use distill_bevy::{RaymarchRenderTarget, SectionView};
use distill_core::Field;

use super::{Lengths, MeasureGizmos, field::ModelField};
use crate::{
    object::OpenObject,
    ui::theme::{self, space},
    view::camera::pointer::{CameraView, ViewPointer},
};

/// The radius of the marks the tools draw at points, in logical pixels.
const MARK_PIXELS: f32 = 5.0;

/// What the tools read of the 3D view.
#[derive(SystemParam)]
pub(super) struct View<'w, 's> {
    pub(super) field: Res<'w, ModelField>,
    targets: Query<'w, 's, (&'static RaymarchRenderTarget, &'static GlobalTransform)>,
    section: Res<'w, SectionView>,
    object: Option<Res<'w, OpenObject>>,
    pointer: ViewPointer<'w, 's>,
}

impl View<'_, '_> {
    /// What the tools work with in this frame, or `None` until the field has been read.
    pub(super) fn frame(&self) -> Option<Frame<'_>> {
        let copy = self.field.copy.as_ref()?;
        let field = Field::sparse(&copy.field);
        let (_, world_from_grid) = self
            .targets
            .iter()
            .find(|(target, _)| target.source_entity == copy.model)?;
        let section = &*self.section;
        Some(Frame {
            model: copy.model,
            field,
            lengths: Lengths::new(self.object.as_ref().and_then(|object| object.model_unit())),
            world_from_grid: *world_from_grid,
            view: self.pointer.view(),
            cursor: self.pointer.cursor(),
            over_view: self.pointer.is_over_view(),
            kept: (section.enabled).then(|| (section.point(&field.grid), section.cut_normal())),
        })
    }
}

/// The model, the camera and the cursor, for one frame.
pub(super) struct Frame<'a> {
    pub(super) model: Entity,
    pub(super) field: Field<'a>,
    pub(super) lengths: Lengths,
    world_from_grid: GlobalTransform,
    view: CameraView<'a>,
    pub(super) cursor: Option<Vec2>,
    /// Whether the cursor is over the 3D view, and not over any of the editor's windows.
    pub(super) over_view: bool,
    /// The section's plane, as a point on it and its normal, which points towards the part that
    /// is cut away.
    pub(super) kept: Option<(Vec3, Vec3)>,
}

impl Frame<'_> {
    /// Converts `point` from the space of the model's grid to the world.
    pub(super) fn world(&self, point: Vec3) -> Vec3 {
        self.world_from_grid.transform_point(point)
    }

    /// The position in the window of `point`, which is in the space of the model's grid.
    pub(super) fn on_screen(&self, point: Vec3) -> Option<Vec2> {
        self.view.on_screen(self.world(point))
    }

    /// The surface that the preview draws under the cursor, if the cursor is over the view.
    pub(super) fn under_cursor(&self) -> Option<Surface> {
        self.surface_at_cursor().filter(|_| self.over_view)
    }

    /// The surface that the preview draws under the cursor, wherever the cursor is.
    pub(super) fn surface_at_cursor(&self) -> Option<Surface> {
        let ray = self.view.ray(self.cursor?)?;
        let grid_from_world = self.world_from_grid.affine().inverse();
        surface_hit(
            &self.field,
            grid_from_world.transform_point3(ray.origin),
            grid_from_world.transform_vector3(*ray.direction),
            self.kept,
        )
    }

    /// Marks `point` with a small sphere that has a radius of about [`MARK_PIXELS`] on screen.
    pub(super) fn mark(&self, gizmos: &mut Gizmos<MeasureGizmos>, point: Vec3, color: Color) {
        let point = self.world(point);
        let away = self.view.position().distance(point);
        gizmos.sphere(
            Isometry3d::from_translation(point),
            MARK_PIXELS * away / self.view.pixels_per_unit(),
            color,
        );
    }

    /// Puts `text` next to `point` on screen.
    pub(super) fn label(&self, labels: &mut Labels, point: Vec3, text: String) {
        if let Some(at) = self.on_screen(point) {
            labels.0.push((at, text));
        }
    }
}

/// A point on the surface that the preview draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Surface {
    pub(super) point: Vec3,
    /// Whether the point is on the face where a section cuts the model, and not on the model's
    /// own surface.
    pub(super) cut_face: bool,
}

/// Where the ray from `origin` along `direction` first meets the solid as the preview draws it,
/// in the grid's space. The section goes through `kept.0`, and its normal `kept.1` points
/// towards the part that is cut away.
///
/// Usually, this is where the ray first enters the solid after leaving the part that is cut
/// away. If the ray is already inside the solid when it leaves that part, it is the point where
/// it does so, on the cut face.
fn surface_hit(
    field: &Field,
    origin: Vec3,
    direction: Vec3,
    kept: Option<(Vec3, Vec3)>,
) -> Option<Surface> {
    let direction = direction.try_normalize()?;
    let (mut start, mut end) = (0.0, f32::INFINITY);
    if let Some((point, normal)) = kept {
        let past = normal.dot(origin - point);
        let rate = normal.dot(direction);
        if rate.abs() < 1e-7 {
            if past > 0.0 {
                return None;
            }
        } else {
            let crossing = -past / rate;
            if rate < 0.0 {
                start = crossing.max(0.0);
            } else {
                end = crossing;
            }
        }
        if start > end {
            return None;
        }
        let cut_face = origin + direction * start;
        let bounds = field.grid.bounds();
        if start > 0.0
            && cut_face.cmpge(bounds.min).all()
            && cut_face.cmple(bounds.max).all()
            && field.sample(cut_face) < 0.0
        {
            return Some(Surface {
                point: cut_face,
                cut_face: true,
            });
        }
    }
    // Hits are ordered from near to far, so none past `end` can be the right one.
    field
        .hits(origin, direction)
        .take_while(|hit| hit.distance <= end)
        .find(|hit| hit.entering && hit.distance >= start)
        .map(|hit| Surface {
            point: hit.point,
            cut_face: false,
        })
}

/// The labels that the tools put next to what they draw in this frame, in the window's space.
#[derive(Resource, Default)]
pub(super) struct Labels(Vec<(Vec2, String)>);

/// Removes the labels of the last frame, before the tools add those of this one.
pub(super) fn clear_labels(mut labels: ResMut<Labels>) {
    labels.0.clear();
}

/// Draws the tools' labels, underneath the editor's windows.
pub(super) fn draw_labels(mut contexts: EguiContexts, labels: Res<Labels>) -> Result {
    if labels.0.is_empty() {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::new("measure labels"),
    ));
    for (at, text) in &labels.0 {
        let at = egui::pos2(at.x, at.y) + egui::vec2(12.0, -12.0);
        let galley = painter.layout_no_wrap(
            text.clone(),
            egui::TextStyle::Body.resolve(&ctx.global_style()),
            theme::text::STRONG,
        );
        let rect = egui::Rect::from_min_size(at, galley.size()).expand(space::SMALL);
        painter.rect_filled(rect, theme::ROUNDING, theme::surface::LABEL);
        painter.galley(at, galley, theme::text::STRONG);
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use bevy::math::UVec3;
    use distill_core::SdfGrid;

    use super::*;

    /// A sphere of radius 1 at the origin, on a grid from -2 to 2.
    pub(in crate::ui::editor::measure) fn sphere() -> (SdfGrid, Vec<f32>) {
        shell(1.0, None)
    }

    /// A sphere with the radius `outer` at the origin, on a grid from -2 to 2. If `inner` is
    /// given, everything within that radius is hollow.
    pub(in crate::ui::editor::measure) fn shell(
        outer: f32,
        inner: Option<f32>,
    ) -> (SdfGrid, Vec<f32>) {
        let grid = SdfGrid {
            min: Vec3::splat(-2.0),
            voxel_size: 0.0625,
            resolution: UVec3::splat(64),
        };
        let values = grid
            .indices()
            .map(|index| {
                let r = grid.voxel_center(index).length();
                let solid = r - outer;
                inner.map_or(solid, |inner| solid.max(inner - r))
            })
            .collect();
        (grid, values)
    }

    fn hit(origin: Vec3, kept: Option<(Vec3, Vec3)>) -> Option<Surface> {
        let (grid, values) = sphere();
        let field = Field::new(grid, &values).unwrap();
        surface_hit(&field, origin, -Vec3::Z, kept)
    }

    #[test]
    fn a_ray_meets_the_sphere_where_it_enters() {
        let surface = hit(Vec3::new(0.0, 0.0, 5.0), None).unwrap();
        assert!(surface.point.abs_diff_eq(Vec3::Z, 0.01), "{surface:?}");
        assert!(!surface.cut_face);
    }

    #[test]
    fn a_ray_that_misses_meets_nothing() {
        assert_eq!(hit(Vec3::new(1.5, 0.0, 5.0), None), None);
    }

    #[test]
    fn past_a_section_the_ray_meets_the_cut_face() {
        // The section goes through the centre and cuts away the +Z half, on the side of the
        // ray's origin.
        let surface = hit(Vec3::new(0.3, 0.2, 5.0), Some((Vec3::ZERO, Vec3::Z))).unwrap();
        assert!(
            surface.point.abs_diff_eq(Vec3::new(0.3, 0.2, 0.0), 1e-5),
            "{surface:?}"
        );
        assert!(surface.cut_face);
    }

    #[test]
    fn a_section_cutting_away_the_far_side_leaves_the_near_surface() {
        let surface = hit(Vec3::new(0.0, 0.0, 5.0), Some((Vec3::ZERO, -Vec3::Z))).unwrap();
        assert!(surface.point.abs_diff_eq(Vec3::Z, 0.01), "{surface:?}");
        assert!(!surface.cut_face);
    }
}
