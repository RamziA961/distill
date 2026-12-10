//! The ruler: while it is on, the point on the model's surface under the cursor is marked
//! with its coordinates, a click places a point there, and two points are joined by a line
//! labelled with how far apart they are. A drag still turns the camera; dragging an end
//! moves it. Points are on the surface the preview draws, past the part a section cuts
//! away, in model units.

use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
    window::PrimaryWindow,
};
use bevy_egui::{EguiContexts, egui, input::EguiWantsInput};
use distill_bevy::{
    FieldAt, PipelineStatus, RaymarchRenderTarget, SdfData, SdfPipeline, SectionView,
};
use distill_core::{Field, SdfGrid};

use crate::camera::{
    marker::CameraMarkerPrimary,
    systems::controls::{ViewPointerTaken, pointer_over_view},
};

/// How far the cursor may move between pressing and letting go for a click, rather than a
/// drag, in logical pixels.
const CLICK_PIXELS: f32 = 4.0;

/// How near the cursor must come to an end to take it, in logical pixels.
const GRAB_PIXELS: f32 = 10.0;

/// The radius of the marks at the ends and under the cursor, in logical pixels.
const MARK_PIXELS: f32 = 5.0;

const LINE_COLOR: Color = Color::srgb(1.0, 0.8, 0.1);
const HOVER_COLOR: Color = Color::WHITE;

/// The ruler's lines: drawn over the model, so the line shows through it.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub struct RulerGizmos;

pub struct RulerPlugin;

impl Plugin for RulerPlugin {
    fn build(&self, app: &mut App) {
        app.init_gizmo_group::<RulerGizmos>()
            .init_resource::<Ruler>()
            .add_systems(Startup, configure)
            .add_systems(
                Update,
                measure
                    .after(super::section_gizmo::SectionHandles)
                    .before(crate::camera::plugin::CameraControls),
            );
    }
}

fn configure(mut store: ResMut<GizmoConfigStore>) {
    let (config, _) = store.config_mut::<RulerGizmos>();
    config.depth_bias = -1.0;
    config.line.width = 2.0;
}

/// The ruler: whether it is on, and what it has measured, in the model's grid space.
#[derive(Resource, Debug, Default)]
pub struct Ruler {
    pub enabled: bool,
    /// The model the points are on.
    model: Option<Entity>,
    /// The points placed: none, the first, or both ends.
    ends: Vec<Vec3>,
    /// The point on the surface under the cursor.
    hovered: Option<Vec3>,
    /// The end being dragged.
    dragging: Option<usize>,
    /// Where the cursor was when the button went down, for a press that may be a click.
    pressed: Option<Vec2>,
    /// The ends and the point under the cursor, where they are on screen, with how far
    /// apart the ends are: what the labels show.
    labels: Labels,
}

/// What the ruler's labels show, in window space.
#[derive(Debug, Default)]
struct Labels {
    /// The middle of the line, and the ends' difference in model units.
    line: Option<(Vec2, Vec3)>,
    /// The point under the cursor, and where it is in model units.
    hovered: Option<(Vec2, Vec3)>,
}

/// A copy of the field the preview draws, read back from the GPU.
struct ReadField {
    model: Entity,
    at: FieldAt,
    grid: SdfGrid,
    values: Vec<f32>,
    /// Set when the field has changed since: read again once the pipeline settles.
    stale: bool,
}

/// Finds the point under the cursor, places and drags the ends, and draws the ruler.
#[allow(clippy::too_many_arguments)]
fn measure(
    mut ruler: ResMut<Ruler>,
    models: Query<(Entity, &SdfData, &SdfPipeline, Option<&PipelineStatus>)>,
    changed: Query<(), Changed<SdfData>>,
    targets: Query<(&RaymarchRenderTarget, &GlobalTransform)>,
    section: Res<SectionView>,
    camera: Single<(&Camera, &GlobalTransform), With<CameraMarkerPrimary>>,
    window: Single<&Window, With<PrimaryWindow>>,
    buttons: Res<ButtonInput<MouseButton>>,
    egui: Res<EguiWantsInput>,
    mut taken: ResMut<ViewPointerTaken>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut gizmos: Gizmos<RulerGizmos>,
    mut read: Local<Option<ReadField>>,
    mut failed: Local<bool>,
) {
    let ruler = ruler.as_mut();
    ruler.hovered = None;
    ruler.labels = Labels::default();
    let model = models.iter().next();
    if !ruler.enabled || ruler.model != model.map(|(entity, ..)| entity) {
        ruler.ends.clear();
        ruler.dragging = None;
        ruler.pressed = None;
        ruler.model = model.map(|(entity, ..)| entity);
    }
    // A run landing, or another step previewed, changes it.
    if !changed.is_empty() {
        *failed = false;
        if let Some(read) = read.as_mut() {
            read.stale = true;
        }
    }
    let Some((entity, sdf, pipeline, status)) = model else {
        *read = None;
        return;
    };
    if !ruler.enabled {
        *read = None;
        return;
    }
    let Some((_, world_from_grid)) = targets
        .iter()
        .find(|(target, _)| target.source_entity == entity)
    else {
        return;
    };
    let (camera, camera_transform) = *camera;
    let world_from_grid = *world_from_grid;
    let grid_from_world = world_from_grid.affine().inverse();

    // The field the preview draws, read again when it has changed and settled.
    let at = pipeline.preview.map_or(FieldAt::Result, FieldAt::Step);
    let settled = status.is_none_or(PipelineStatus::is_settled);
    let current = read
        .as_ref()
        .is_some_and(|read| read.model == entity && read.at == at && (!read.stale || !settled));
    // A copy that failed is tried again only once the field changes.
    if !current && !*failed {
        match sdf.read_back_at(at, &device, &queue) {
            Some(Ok(values)) => {
                *read = Some(ReadField {
                    model: entity,
                    at,
                    grid: sdf.grid,
                    values,
                    stale: false,
                });
            }
            Some(Err(error)) => {
                error!("The ruler cannot read the model's field back: {error}");
                *failed = true;
            }
            None => {}
        }
    }
    let Some(read) = read.as_ref() else {
        return;
    };
    let Some(field) = Field::new(read.grid, &read.values) else {
        return;
    };

    let on_screen = |point: Vec3| {
        camera
            .world_to_viewport(camera_transform, world_from_grid.transform_point(point))
            .ok()
    };
    let cursor = window.cursor_position();
    let over_view = pointer_over_view(&window, camera, &egui);
    // The section's handles, which run first, have the pointer.
    let handles_have_it = taken.0;

    // The point on the surface under the cursor.
    if let Some(cursor) = cursor
        && ((over_view && !handles_have_it) || ruler.dragging.is_some())
        && let Ok(ray) = camera.viewport_to_world(camera_transform, cursor)
    {
        let kept = section
            .enabled
            .then(|| (section.point(&field.grid), section.cut_normal()));
        ruler.hovered = surface_hit(
            &field,
            grid_from_world.transform_point3(ray.origin),
            grid_from_world.transform_vector3(*ray.direction),
            kept,
        );
    }

    // The end under the cursor, the nearest if both are.
    let near_end = cursor
        .filter(|_| over_view && !handles_have_it)
        .and_then(|cursor| {
            ruler
                .ends
                .iter()
                .enumerate()
                .filter_map(|(i, &end)| Some((i, on_screen(end)?.distance(cursor))))
                .filter(|&(_, distance)| distance <= GRAB_PIXELS)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        });

    if buttons.just_pressed(MouseButton::Left) && over_view && !handles_have_it {
        ruler.dragging = near_end;
        ruler.pressed = cursor.filter(|_| near_end.is_none());
    }
    if let Some(end) = ruler.dragging {
        if let Some(hovered) = ruler.hovered {
            ruler.ends[end] = hovered;
        }
        if !buttons.pressed(MouseButton::Left) {
            ruler.dragging = None;
        }
    }
    if buttons.just_released(MouseButton::Left)
        && let Some(pressed) = ruler.pressed.take()
        && cursor.is_some_and(|cursor| cursor.distance(pressed) <= CLICK_PIXELS)
        && let Some(hovered) = ruler.hovered
    {
        if ruler.ends.len() == 2 {
            ruler.ends.clear();
        }
        ruler.ends.push(hovered);
    }
    if !buttons.pressed(MouseButton::Left) {
        ruler.pressed = None;
    }
    taken.0 |= near_end.is_some() || ruler.dragging.is_some();

    // Draws the ends, the line and the point under the cursor, and keeps their labels.
    let world = |point: Vec3| world_from_grid.transform_point(point);
    // Pixels on screen a world unit covers one unit in front of the camera.
    let eye = camera_transform.translation();
    let ahead = eye + camera_transform.forward() * 1.0;
    let pixels_per_unit = camera
        .world_to_viewport(camera_transform, ahead)
        .ok()
        .zip(
            camera
                .world_to_viewport(camera_transform, ahead + camera_transform.right() * 1.0)
                .ok(),
        )
        .map_or(1.0, |(a, b)| a.distance(b).max(1e-3));
    // A mark's radius in the world: about `MARK_PIXELS` on screen where `point` is.
    let mark = |point: Vec3| MARK_PIXELS * eye.distance(world(point)) / pixels_per_unit;
    for &end in &ruler.ends {
        gizmos.sphere(
            Isometry3d::from_translation(world(end)),
            mark(end),
            LINE_COLOR,
        );
    }
    if let [first, second] = ruler.ends[..] {
        gizmos.line(world(first), world(second), LINE_COLOR);
        if let Some(middle) = on_screen((first + second) / 2.0) {
            ruler.labels.line = Some((middle, second - first));
        }
    }
    if let Some(hovered) = ruler.hovered
        && ruler.dragging.is_none()
    {
        let color = if near_end.is_some() {
            LINE_COLOR
        } else {
            HOVER_COLOR
        };
        gizmos.sphere(
            Isometry3d::from_translation(world(hovered)),
            mark(hovered),
            color,
        );
        if let Some(on_screen) = on_screen(hovered) {
            ruler.labels.hovered = Some((on_screen, hovered));
        }
    }
}

/// Draws the length of the line beside its middle, and the coordinates of the point under
/// the cursor beside it, under the editor's windows.
pub(super) fn draw_labels(mut contexts: EguiContexts, ruler: Res<Ruler>) -> Result {
    if !ruler.enabled {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::new("ruler labels"),
    ));
    let label = |at: Vec2, text: String| {
        let at = egui::pos2(at.x, at.y) + egui::vec2(12.0, -12.0);
        let galley =
            painter.layout_no_wrap(text, egui::FontId::proportional(14.0), egui::Color32::WHITE);
        let rect = egui::Rect::from_min_size(at, galley.size()).expand(4.0);
        painter.rect_filled(rect, 4.0, egui::Color32::from_black_alpha(180));
        painter.galley(at, galley, egui::Color32::WHITE);
    };
    if let Some((at, apart)) = ruler.labels.line {
        label(
            at,
            format!(
                "{}\nx {}  y {}  z {}",
                number(apart.length()),
                number(apart.x),
                number(apart.y),
                number(apart.z)
            ),
        );
    }
    if let Some((at, point)) = ruler.labels.hovered {
        label(
            at,
            format!(
                "x {}  y {}  z {}",
                number(point.x),
                number(point.y),
                number(point.z)
            ),
        );
    }
    Ok(())
}

/// `value` to four significant figures, without an exponent.
fn number(value: f32) -> String {
    if value == 0.0 || !value.is_finite() {
        return format!("{value}");
    }
    let decimals = (3 - value.abs().log10().floor() as i32).clamp(0, 6) as usize;
    format!("{value:.decimals$}")
}

/// Where the ray from `origin` along `direction` first meets the solid as the preview draws
/// it, in the grid's space: where it first enters the solid, past the part cut away by the
/// section through `kept.0` whose normal `kept.1` points to that part; or, if the ray is
/// inside the solid where it leaves the part cut away, there, on the cut face.
fn surface_hit(
    field: &Field,
    origin: Vec3,
    direction: Vec3,
    kept: Option<(Vec3, Vec3)>,
) -> Option<Vec3> {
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
            return Some(cut_face);
        }
    }
    field
        .ray(origin, direction)
        .into_iter()
        .find(|hit| hit.entering && (start..=end).contains(&hit.distance))
        .map(|hit| hit.point)
}

#[cfg(test)]
mod tests {
    use bevy::math::UVec3;

    use super::*;

    /// A sphere of radius 1 at the origin, on a grid from -2 to 2.
    fn sphere() -> (SdfGrid, Vec<f32>) {
        let grid = SdfGrid {
            min: Vec3::splat(-2.0),
            voxel_size: 0.125,
            resolution: 32,
        };
        let mut values = vec![0.0; grid.voxel_count()];
        for z in 0..32 {
            for y in 0..32 {
                for x in 0..32 {
                    let index = UVec3::new(x, y, z);
                    values[grid.linear_index(index)] = grid.voxel_center(index).length() - 1.0;
                }
            }
        }
        (grid, values)
    }

    #[test]
    fn a_ray_meets_the_sphere_where_it_enters() {
        let (grid, values) = sphere();
        let field = Field::new(grid, &values).unwrap();
        let hit = surface_hit(&field, Vec3::new(0.0, 0.0, 5.0), -Vec3::Z, None).unwrap();
        assert!(hit.abs_diff_eq(Vec3::Z, 0.01), "{hit}");
    }

    #[test]
    fn a_ray_that_misses_meets_nothing() {
        let (grid, values) = sphere();
        let field = Field::new(grid, &values).unwrap();
        assert_eq!(
            surface_hit(&field, Vec3::new(1.5, 0.0, 5.0), -Vec3::Z, None),
            None
        );
    }

    #[test]
    fn past_a_section_the_ray_meets_the_cut_face() {
        let (grid, values) = sphere();
        let field = Field::new(grid, &values).unwrap();
        // The section through the centre cuts away the +Z half, towards the ray's origin.
        let kept = Some((Vec3::ZERO, Vec3::Z));
        let hit = surface_hit(&field, Vec3::new(0.3, 0.2, 5.0), -Vec3::Z, kept).unwrap();
        assert!(hit.abs_diff_eq(Vec3::new(0.3, 0.2, 0.0), 1e-5), "{hit}");
    }

    #[test]
    fn a_section_cutting_away_the_far_side_leaves_the_near_surface() {
        let (grid, values) = sphere();
        let field = Field::new(grid, &values).unwrap();
        let kept = Some((Vec3::ZERO, -Vec3::Z));
        let hit = surface_hit(&field, Vec3::new(0.0, 0.0, 5.0), -Vec3::Z, kept).unwrap();
        assert!(hit.abs_diff_eq(Vec3::Z, 0.01), "{hit}");
    }

    #[test]
    fn numbers_keep_four_significant_figures() {
        assert_eq!(number(12.3456), "12.35");
        assert_eq!(number(0.123456), "0.1235");
        assert_eq!(number(-3.0), "-3.000");
        assert_eq!(number(1234.5), "1234");
        assert_eq!(number(0.0), "0");
    }
}
