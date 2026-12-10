//! Measuring the model in the 3D view, with one tool at a time, picked in the toolbar: the
//! ruler measures between two points on the surface, and the gauge measures the wall at a
//! point on it and the gaps either side. Both work on the surface the preview draws, past
//! the part a section cuts away, in model units. The model's size and volume are worked out
//! too, for the key. All of it comes from a copy of the field the preview draws, read back
//! from the GPU when it changes and the pipeline settles.

mod gauge;
mod ruler;

use std::sync::Arc;

use bevy::{
    ecs::system::SystemParam,
    math::Affine3A,
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
    tasks::{AsyncComputeTaskPool, Task, block_on, poll_once},
    window::PrimaryWindow,
};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui, input::EguiWantsInput};
use distill_bevy::{
    FieldAt, PendingRead, PipelineStatus, RaymarchRenderTarget, ReadbackError, SdfData,
    SdfPipeline, SectionView,
};
use distill_core::{Field, SdfGrid};

use crate::camera::{marker::CameraMarkerPrimary, systems::controls::pointer_over_view};

/// How far the cursor may move between pressing and letting go for a click, rather than a
/// drag, in logical pixels.
const CLICK_PIXELS: f32 = 4.0;

/// The radius of the marks the tools draw at points, in logical pixels.
const MARK_PIXELS: f32 = 5.0;

/// The colour of a mark at the point under the cursor.
const HOVER_COLOR: Color = Color::WHITE;

/// A measuring tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Ruler,
    Gauge,
}

/// The measuring tool that is on, if one is.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Measure(pub Option<Tool>);

/// The tools' lines: drawn over the model, so they show through it.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub struct MeasureGizmos;

pub struct MeasurePlugin;

impl Plugin for MeasurePlugin {
    fn build(&self, app: &mut App) {
        app.init_gizmo_group::<MeasureGizmos>()
            .init_resource::<Measure>()
            .init_resource::<ModelField>()
            .init_resource::<ModelTotals>()
            .init_resource::<Labels>()
            .init_resource::<ruler::Ruler>()
            .init_resource::<gauge::Gauge>()
            .add_systems(Startup, configure)
            .add_systems(
                Update,
                (read_field, section_extent, ruler::measure, gauge::measure)
                    .chain()
                    .after(super::section_gizmo::SectionHandles)
                    .before(crate::camera::plugin::CameraControls),
            )
            .add_systems(EguiPrimaryContextPass, draw_labels);
    }
}

fn configure(mut store: ResMut<GizmoConfigStore>) {
    let (config, _) = store.config_mut::<MeasureGizmos>();
    config.depth_bias = -1.0;
    config.line.width = 2.0;
}

/// What was last read of the field the preview draws: which model and step, a copy of it
/// while a tool is on, and whether it has changed since; and a read on its way.
#[derive(Resource, Default)]
struct ModelField {
    read: Option<(Entity, FieldAt)>,
    copy: Option<FieldCopy>,
    /// Set when the field has changed since it was last asked for: asked for again once
    /// the pipeline settles.
    stale: bool,
    /// Whether the last read failed: it is tried again only once the field changes.
    failed: bool,
    reading: Option<Reading>,
    /// How many copies have been taken, which numbers each.
    copies: u64,
}

struct FieldCopy {
    model: Entity,
    grid: SdfGrid,
    values: Arc<[f32]>,
    /// Which copy this is, to tell it from the one before.
    number: u64,
}

/// A read of the field, which neither waits for the GPU nor works through the values on
/// this thread: the copy is checked for each frame, and once it arrives another thread takes
/// the values out of it and works out their [`Totals`].
enum Reading {
    Copying(PendingRead),
    Totalling(Task<Result<ReadField, ReadbackError>>),
}

/// The values of a field read back, and its totals.
type ReadField = (Arc<[f32]>, Totals);

/// The size and volume of the model as the preview draws it, which the key shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Totals {
    /// The size of the box around the solid, `None` when there is no solid.
    pub size: Option<Vec3>,
    pub volume: f32,
}

impl Totals {
    fn of(field: Option<Field>) -> Self {
        Self {
            size: field
                .and_then(|field| field.extent(&field.grid.bounds()))
                .map(|bounds| bounds.extent()),
            volume: field.map_or(0.0, |field| field.volume()),
        }
    }
}

/// The [`Totals`] of the open model.
#[derive(Resource, Default)]
pub struct ModelTotals {
    /// `None` until they are first worked out, and while no model is open.
    pub totals: Option<Totals>,
    /// Whether they are being worked out again, for a field that has changed.
    pub updating: bool,
    /// While the section is on, the size of the rectangle around the solid it cuts.
    pub section: Option<Vec2>,
}

/// The labels the tools put beside what they draw this frame, in window space.
#[derive(Resource, Default)]
struct Labels(Vec<(Vec2, String)>);

/// Reads the field the preview draws back from the GPU when it has changed and the
/// pipeline has settled, to work out its [`Totals`] and, while a tool is on, keep a copy
/// in [`ModelField`]; and clears the frame's labels.
#[allow(clippy::too_many_arguments)]
fn read_field(
    measure: Res<Measure>,
    section: Res<SectionView>,
    models: Query<(Entity, &SdfData, &SdfPipeline, Option<&PipelineStatus>)>,
    changed: Query<(), Changed<SdfData>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut field: ResMut<ModelField>,
    mut totals: ResMut<ModelTotals>,
    mut labels: ResMut<Labels>,
) {
    labels.0.clear();
    let field = field.as_mut();
    // A run landing, or another step previewed, changes it.
    if !changed.is_empty() {
        field.stale = true;
        field.failed = false;
    }
    // The copy is for the tools, and for the section's extent.
    let tool_on = measure.0.is_some() || section.enabled;
    if !tool_on {
        field.copy = None;
    }
    let Some((model, sdf, pipeline, status)) = models.iter().next() else {
        *field = ModelField::default();
        *totals = ModelTotals::default();
        return;
    };
    let at = pipeline.preview.map_or(FieldAt::Result, FieldAt::Step);
    // Another model or step is asked for at once, dropping a read of the last one.
    if field.read != Some((model, at)) {
        *field = ModelField::default();
        *totals = ModelTotals::default();
    }

    match field.reading.take() {
        Some(Reading::Copying(pending)) => match pending.is_ready(device.wgpu_device()) {
            Ok(false) => field.reading = Some(Reading::Copying(pending)),
            Ok(true) => {
                let grid = sdf.grid;
                field.reading = Some(Reading::Totalling(AsyncComputeTaskPool::get().spawn(
                    async move {
                        let values: Arc<[f32]> = pending.finish()?.into();
                        let totals = Totals::of(Field::new(grid, &values));
                        Ok((values, totals))
                    },
                )));
            }
            Err(error) => fail(field, &error),
        },
        Some(Reading::Totalling(mut task)) => match block_on(poll_once(&mut task)) {
            None => field.reading = Some(Reading::Totalling(task)),
            Some(Ok((values, found))) => {
                totals.totals = Some(found);
                field.copies += 1;
                let number = field.copies;
                field.copy = tool_on.then_some(FieldCopy {
                    model,
                    grid: sdf.grid,
                    values,
                    number,
                });
            }
            Some(Err(error)) => fail(field, &error),
        },
        None => {}
    }

    let settled = status.is_none_or(PipelineStatus::is_settled);
    let wanted =
        field.read.is_none() || (field.stale && settled) || (tool_on && field.copy.is_none());
    if field.reading.is_none()
        && wanted
        && !field.failed
        && let Some(pending) = sdf.start_read_back_at(at, &device, &queue)
    {
        field.reading = Some(Reading::Copying(pending));
        field.read = Some((model, at));
        // A change from here on is after this read.
        field.stale = false;
    }
    totals.updating = field.reading.is_some();
}

fn fail(field: &mut ModelField, error: &ReadbackError) {
    error!("Cannot read the model's field back to measure it: {error}");
    field.failed = true;
}

/// The colour of the rectangle around the solid the section cuts.
const SECTION_EXTENT_COLOR: Color = Color::srgb(0.2, 0.8, 1.0);

/// The rectangle around the solid the section cuts, as its corners in the model's grid
/// space, kept for the section and the copy of the field it was found for; and a search
/// for it on another thread, as it takes several milliseconds on a large grid.
#[derive(Default)]
struct SectionExtent {
    found_for: Option<ExtentKey>,
    corners: Option<[Vec3; 4]>,
    finding: Option<(ExtentKey, Task<Option<[Vec3; 4]>>)>,
}

/// The section and the copy of the field a rectangle is found for.
type ExtentKey = (SectionView, u64);

/// While the section is on, keeps the rectangle around the solid it cuts, found again on
/// another thread when the section or the field changes, draws it on the plane and gives
/// its size to the key. Until a search ends the last rectangle stays, and a new one starts
/// only once the last has ended, so a drag does not pile them up.
fn section_extent(
    section: Res<SectionView>,
    view: View,
    mut totals: ResMut<ModelTotals>,
    mut gizmos: Gizmos<MeasureGizmos>,
    mut extent: Local<SectionExtent>,
) {
    totals.section = None;
    let (Some(frame), Some(copy)) = (
        view.frame().filter(|_| section.enabled),
        view.field.copy.as_ref(),
    ) else {
        *extent = SectionExtent::default();
        return;
    };
    if let Some((key, task)) = extent.finding.as_mut()
        && let Some(corners) = block_on(poll_once(task))
    {
        extent.found_for = Some(*key);
        extent.corners = corners;
        extent.finding = None;
    }
    let wanted = (*section, copy.number);
    if extent.finding.is_none() && extent.found_for != Some(wanted) {
        let (values, grid) = (Arc::clone(&copy.values), copy.grid);
        let point = section.point(&grid);
        let (u, v) = plane_axes(section.direction);
        let task = AsyncComputeTaskPool::get().spawn(async move {
            let field = Field::new(grid, &values)?;
            let (min, max) = field.extent_in_plane(point, u, v)?;
            Some(
                [
                    (min.x, min.y),
                    (max.x, min.y),
                    (max.x, max.y),
                    (min.x, max.y),
                ]
                .map(|(a, b)| point + u * a + v * b),
            )
        });
        extent.finding = Some((wanted, task));
    }
    let Some(corners) = extent.corners else {
        return;
    };
    for i in 0..4 {
        gizmos.line(
            frame.world(corners[i]),
            frame.world(corners[(i + 1) % 4]),
            SECTION_EXTENT_COLOR,
        );
    }
    totals.section = Some(Vec2::new(
        corners[0].distance(corners[1]),
        corners[1].distance(corners[2]),
    ));
}

/// Two unit axes in the plane facing `direction`, square to each other: the model's other
/// two axes when it faces along one, so the rectangle's sides follow them.
fn plane_axes(direction: Vec3) -> (Vec3, Vec3) {
    let normal = direction.normalize();
    let along = |axis: Vec3| normal.dot(axis).abs();
    // The axis least along the normal, the first of any tied.
    let axis = [Vec3::X, Vec3::Y, Vec3::Z]
        .into_iter()
        .min_by(|a, b| along(*a).total_cmp(&along(*b)))
        .unwrap_or(Vec3::X);
    let u = (axis - normal * normal.dot(axis)).normalize();
    (u, normal.cross(u))
}

/// What the tools read of the 3D view.
#[derive(SystemParam)]
struct View<'w, 's> {
    field: Res<'w, ModelField>,
    targets: Query<'w, 's, (&'static RaymarchRenderTarget, &'static GlobalTransform)>,
    section: Res<'w, SectionView>,
    camera: Single<'w, 's, (&'static Camera, &'static GlobalTransform), With<CameraMarkerPrimary>>,
    window: Single<'w, 's, &'static Window, With<PrimaryWindow>>,
    egui: Res<'w, EguiWantsInput>,
}

impl View<'_, '_> {
    /// What the tools work with this frame: `None` until the field has been read.
    fn frame(&self) -> Option<Frame<'_>> {
        let copy = self.field.copy.as_ref()?;
        let field = Field::new(copy.grid, &copy.values)?;
        let (_, world_from_grid) = self
            .targets
            .iter()
            .find(|(target, _)| target.source_entity == copy.model)?;
        let (camera, camera_transform) = *self.camera;
        // Pixels a world unit covers one unit in front of the camera.
        let ahead = camera_transform.translation() + camera_transform.forward() * 1.0;
        let pixels_per_unit = camera
            .world_to_viewport(camera_transform, ahead)
            .ok()
            .zip(
                camera
                    .world_to_viewport(camera_transform, ahead + camera_transform.right() * 1.0)
                    .ok(),
            )
            .map_or(1.0, |(a, b)| a.distance(b).max(1e-3));
        Some(Frame {
            model: copy.model,
            field,
            world_from_grid: *world_from_grid,
            grid_from_world: world_from_grid.affine().inverse(),
            camera,
            camera_transform,
            cursor: self.window.cursor_position(),
            over_view: pointer_over_view(&self.window, camera, &self.egui),
            kept: self
                .section
                .enabled
                .then(|| (self.section.point(&copy.grid), self.section.cut_normal())),
            pixels_per_unit,
        })
    }
}

/// The model, the camera and the cursor, for one frame.
struct Frame<'a> {
    model: Entity,
    field: Field<'a>,
    world_from_grid: GlobalTransform,
    grid_from_world: Affine3A,
    camera: &'a Camera,
    camera_transform: &'a GlobalTransform,
    cursor: Option<Vec2>,
    /// Whether the cursor is over the 3D view, away from the editor's windows.
    over_view: bool,
    /// The section's plane, as a point on it and its normal towards the part cut away.
    kept: Option<(Vec3, Vec3)>,
    pixels_per_unit: f32,
}

impl Frame<'_> {
    /// `point`, in the model's grid space, in the world.
    fn world(&self, point: Vec3) -> Vec3 {
        self.world_from_grid.transform_point(point)
    }

    /// Where `point`, in the model's grid space, is in the window.
    fn on_screen(&self, point: Vec3) -> Option<Vec2> {
        self.camera
            .world_to_viewport(self.camera_transform, self.world(point))
            .ok()
    }

    /// The radius of a mark at `point` that is about [`MARK_PIXELS`] across on screen.
    fn mark_radius(&self, point: Vec3) -> f32 {
        MARK_PIXELS
            * self
                .camera_transform
                .translation()
                .distance(self.world(point))
            / self.pixels_per_unit
    }

    /// The surface the preview draws under the cursor, if the cursor is over the view.
    fn under_cursor(&self) -> Option<Surface> {
        self.surface_at_cursor().filter(|_| self.over_view)
    }

    /// The surface the preview draws under the cursor, wherever the cursor is.
    fn surface_at_cursor(&self) -> Option<Surface> {
        let cursor = self.cursor?;
        let ray = self
            .camera
            .viewport_to_world(self.camera_transform, cursor)
            .ok()?;
        surface_hit(
            &self.field,
            self.grid_from_world.transform_point3(ray.origin),
            self.grid_from_world.transform_vector3(*ray.direction),
            self.kept,
        )
    }

    /// Marks `point` with a small sphere.
    fn mark(&self, gizmos: &mut Gizmos<MeasureGizmos>, point: Vec3, color: Color) {
        gizmos.sphere(
            Isometry3d::from_translation(self.world(point)),
            self.mark_radius(point),
            color,
        );
    }

    /// Puts `text` beside `point` on screen.
    fn label(&self, labels: &mut Labels, point: Vec3, text: String) {
        if let Some(at) = self.on_screen(point) {
            labels.0.push((at, text));
        }
    }
}

/// A press of the left button that becomes a click if let go near where it started.
#[derive(Debug, Default)]
struct Click(Option<Vec2>);

impl Click {
    /// Starts a press at `cursor`.
    fn press(&mut self, cursor: Option<Vec2>) {
        self.0 = cursor;
    }

    /// Whether the press was let go this frame as a click.
    fn clicked(&mut self, buttons: &ButtonInput<MouseButton>, cursor: Option<Vec2>) -> bool {
        let clicked = buttons.just_released(MouseButton::Left)
            && self
                .0
                .zip(cursor)
                .is_some_and(|(pressed, cursor)| pressed.distance(cursor) <= CLICK_PIXELS);
        if !buttons.pressed(MouseButton::Left) {
            self.0 = None;
        }
        clicked
    }
}

/// Draws the tools' labels, under the editor's windows.
fn draw_labels(mut contexts: EguiContexts, labels: Res<Labels>) -> Result {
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
            egui::FontId::proportional(14.0),
            egui::Color32::WHITE,
        );
        let rect = egui::Rect::from_min_size(at, galley.size()).expand(4.0);
        painter.rect_filled(rect, 4.0, egui::Color32::from_black_alpha(180));
        painter.galley(at, galley, egui::Color32::WHITE);
    }
    Ok(())
}

/// `value` to four significant figures, without an exponent.
pub(super) fn number(value: f32) -> String {
    if value == 0.0 || !value.is_finite() {
        return format!("{value}");
    }
    let decimals = decimals(value);
    format!("{value:.decimals$}")
}

/// The decimals that give `value` four significant figures, from none to six.
pub(super) fn decimals(value: f32) -> usize {
    if value == 0.0 || !value.is_finite() {
        return 0;
    }
    (3 - value.abs().log10().floor() as i32).clamp(0, 6) as usize
}

/// A point on the surface the preview draws.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Surface {
    point: Vec3,
    /// Whether it is on the face a section cuts, rather than the model's own surface.
    cut_face: bool,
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
    field
        .ray(origin, direction)
        .into_iter()
        .find(|hit| hit.entering && (start..=end).contains(&hit.distance))
        .map(|hit| Surface {
            point: hit.point,
            cut_face: false,
        })
}

#[cfg(test)]
mod tests {
    use bevy::math::UVec3;

    use super::*;

    /// A sphere of radius 1 at the origin, on a grid from -2 to 2.
    pub(super) fn sphere() -> (SdfGrid, Vec<f32>) {
        shell(1.0, None)
    }

    /// A sphere of radius `outer`, hollowed inside `inner` if given, at the origin, on a
    /// grid from -2 to 2.
    pub(super) fn shell(outer: f32, inner: Option<f32>) -> (SdfGrid, Vec<f32>) {
        let grid = SdfGrid {
            min: Vec3::splat(-2.0),
            voxel_size: 0.0625,
            resolution: 64,
        };
        let mut values = vec![0.0; grid.voxel_count()];
        for z in 0..64 {
            for y in 0..64 {
                for x in 0..64 {
                    let index = UVec3::new(x, y, z);
                    let r = grid.voxel_center(index).length();
                    let solid = r - outer;
                    values[grid.linear_index(index)] =
                        inner.map_or(solid, |inner| solid.max(inner - r));
                }
            }
        }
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
        // The section through the centre cuts away the +Z half, towards the ray's origin.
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

    #[test]
    fn a_plane_square_to_an_axis_lies_along_the_others() {
        assert_eq!(plane_axes(Vec3::X), (Vec3::Y, Vec3::Z));
        assert_eq!(plane_axes(Vec3::Z), (Vec3::X, Vec3::Y));
        let (u, v) = plane_axes(-Vec3::Y);
        assert_eq!((u, v.abs()), (Vec3::X, Vec3::Z));
        let tilted = Vec3::new(1.0, 2.0, 3.0).normalize();
        let (u, v) = plane_axes(tilted);
        for dot in [u.dot(v), u.dot(tilted), v.dot(tilted)] {
            assert!(dot.abs() < 1e-6);
        }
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
