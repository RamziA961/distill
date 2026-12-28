//! The floor. This is a grid below the lowest point of the model. The distance between its lines
//! is a round number of model units, and one line in each direction goes through the model's
//! origin. As the camera moves away, the lines get further apart by factors of ten. They fade
//! with the distance from what the camera looks at. The floor is only visible from above, so it
//! does not hide the bottom of the model when seen from below.

use bevy::{
    asset::embedded_asset,
    camera::visibility::NoFrustumCulling,
    light::NotShadowCaster,
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};
use distill_bevy::SdfPipeline;

use crate::{
    ui::editor::ModelTotals,
    view::camera::{CameraControls, MainCamera, orbit::OrbitCamera},
};

/// How far the floor extends from what the camera looks at, as a multiple of the camera's
/// distance from it.
const REACH: f32 = 3.0;

/// The smallest distance between lines, as a multiple of the camera's distance from what it
/// looks at. Lines that are closer together have faded away.
const CLOSEST: f32 = 0.02;

/// Makes the floor be drawn before everything else that is transparent, such as the section
/// plane, which is above it. This number is further away than the camera can be from anything.
const DRAWN_FIRST: f32 = -10_000.0;

/// Whether the floor is shown.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShowFloor(pub bool);

impl Default for ShowFloor {
    fn default() -> Self {
        Self(true)
    }
}

/// The distance between the closest lines that can still be seen well, in model units.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct FloorSpacing(pub f32);

#[derive(Component)]
struct Floor;

/// Draws the lines of the floor on a flat square, which is transparent between them.
#[derive(Asset, AsBindGroup, Clone, Debug, TypePath)]
struct FloorMaterial {
    #[uniform(0)]
    lines: Lines,
}

impl Material for FloorMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://distill/view/scene/floor.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn depth_bias(&self) -> f32 {
        DRAWN_FIRST
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

/// The positions of the floor's lines in the world, along X and Z.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
struct Lines {
    /// The position of the model's origin, from which the lines are counted.
    origin: Vec2,
    /// The point from which the floor fades, and the distance at which it is gone.
    center: Vec2,
    reach: f32,
    /// The distance between the closest lines. Lines that are ten times as far apart are
    /// stronger.
    spacing: f32,
    /// How much the closest lines have faded, from 0 to 1. At 1, the next ones take their place.
    faded: f32,
}

impl Lines {
    /// The lines for a model that is drawn with the transform `model`, seen from a camera at
    /// `orbit`.
    fn new(model: &GlobalTransform, orbit: &OrbitCamera) -> Self {
        let scale = model.scale().x;
        // Use powers of ten of a model unit.
        let closest = (orbit.distance * CLOSEST / scale).log10();
        Self {
            origin: model.translation().xz(),
            center: orbit.target.xz(),
            reach: orbit.distance * REACH,
            spacing: 10_f32.powf(closest.floor()) * scale,
            faded: closest - closest.floor(),
        }
    }

    /// The distance between the closest lines that have not mostly faded.
    fn seen_spacing(&self) -> f32 {
        if self.faded < 0.5 {
            self.spacing
        } else {
            self.spacing * 10.0
        }
    }
}

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "floor.wesl");
    app.add_plugins(MaterialPlugin::<FloorMaterial>::default())
        .init_resource::<ShowFloor>()
        .init_resource::<FloorSpacing>()
        .add_systems(Startup, spawn)
        .add_systems(Update, lay.after(CameraControls));
}

fn spawn(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<FloorMaterial>>,
) {
    commands.spawn((
        Floor,
        Mesh3d(meshes.add(Plane3d::new(Vec3::Y, Vec2::ONE))),
        MeshMaterial3d(materials.add(FloorMaterial {
            lines: Lines::default(),
        })),
        Visibility::Hidden,
        // This also leaves the floor out when the view frames everything that is shown, because
        // it then has no bounds.
        NoFrustumCulling,
        NotShadowCaster,
    ));
}

/// Places the floor below the open model, and around what the camera looks at. If the model has
/// no solid yet, the floor is at the height of the origin.
#[allow(clippy::too_many_arguments)]
fn lay(
    show: Res<ShowFloor>,
    totals: Res<ModelTotals>,
    mut spacing: ResMut<FloorSpacing>,
    mut materials: ResMut<Assets<FloorMaterial>>,
    model: Query<(Entity, &GlobalTransform), With<SdfPipeline>>,
    camera: Single<&OrbitCamera, With<MainCamera>>,
    floor: Single<
        (
            &mut Transform,
            &mut Visibility,
            &MeshMaterial3d<FloorMaterial>,
        ),
        With<Floor>,
    >,
    // The last model that was measured and its lowest point. This is kept while the model is
    // measured again.
    mut lowest: Local<Option<(Entity, f32)>>,
) {
    let (mut transform, mut visibility, material) = floor.into_inner();
    let model = model.iter().next();
    if let (Some((entity, _)), Some(totals)) = (model, totals.totals) {
        *lowest = Some((entity, totals.bounds.map_or(0.0, |bounds| bounds.min.y)));
    }
    let measured = lowest.filter(|(entity, _)| model.is_some_and(|(open, _)| open == *entity));
    let (Some((_, model)), Some((_, lowest)), true) = (model, measured, show.0) else {
        visibility.set_if_neq(Visibility::Hidden);
        return;
    };
    let lines = Lines::new(model, &camera);
    let height = model.transform_point(Vec3::Y * lowest).y;
    transform.set_if_neq(Transform {
        translation: Vec3::new(lines.center.x, height, lines.center.y),
        scale: Vec3::new(lines.reach, 1.0, lines.reach),
        ..default()
    });
    visibility.set_if_neq(Visibility::Visible);
    spacing.set_if_neq(FloorSpacing(lines.seen_spacing() / model.scale().x));
    // Only mark the material as changed if it really changed, because this sends it to the GPU
    // again.
    if materials.get(material).is_some_and(|m| m.lines != lines)
        && let Some(mut material) = materials.get_mut(material)
    {
        material.lines = lines;
    }
}

#[cfg(test)]
mod tests {
    use distill_core::Aabb;

    use super::*;
    use crate::measure::Totals;

    fn lines(scale: f32, distance: f32) -> Lines {
        let model = GlobalTransform::from(Transform::from_scale(Vec3::splat(scale)));
        let orbit = OrbitCamera::looking_from(Vec3::Z * distance, Vec3::ZERO);
        Lines::new(&model, &orbit)
    }

    /// Whatever units a model uses, the distance between its lines is a power of ten of them,
    /// and looks about the same in the view.
    #[test]
    fn lines_are_powers_of_ten_of_a_model_unit() {
        for scale in [0.003, 0.2, 1.0, 70.0] {
            for distance in [0.3, 1.0, 11.0, 400.0] {
                let lines = lines(scale, distance);
                let power = (lines.spacing / scale).log10();
                assert!((power - power.round()).abs() < 1e-3, "{lines:?}");
                let share = lines.spacing / distance / CLOSEST;
                assert!((0.099..=1.001).contains(&share), "{lines:?}");
            }
        }
    }

    /// As the camera moves away, the closest lines fade completely before they are removed.
    #[test]
    fn lines_fade_before_they_go() {
        let (before, after) = (lines(1.0, 49.9), lines(1.0, 50.1));
        assert!((after.spacing / before.spacing - 10.0).abs() < 1e-3);
        assert!(before.faded > 0.99 && after.faded < 0.01);
        assert!((before.seen_spacing() - after.seen_spacing()).abs() < 1e-3);
    }

    /// The floor is below the lowest point of the solid. It stays there while the model is
    /// measured again, and is hidden when it is switched off.
    #[test]
    fn the_floor_is_under_the_model() {
        let mut app = App::new();
        app.init_resource::<ShowFloor>()
            .init_resource::<FloorSpacing>()
            .init_resource::<Assets<FloorMaterial>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<ModelTotals>()
            .add_systems(Startup, spawn)
            .add_systems(Update, lay);
        let orbit = OrbitCamera::looking_from(Vec3::Z * 5.0, Vec3::ZERO);
        app.world_mut().spawn((MainCamera, orbit));
        let placed = Transform::from_xyz(0.0, 1.0, 0.0).with_scale(Vec3::splat(2.0));
        app.world_mut().spawn((
            SdfPipeline::new(Handle::default()),
            GlobalTransform::from(placed),
        ));
        let height = |app: &mut App| {
            app.update();
            let mut floor =
                (app.world_mut()).query_filtered::<(&Transform, &Visibility), With<Floor>>();
            let (transform, visibility) = floor.single(app.world()).unwrap();
            (*visibility != Visibility::Hidden).then_some(transform.translation.y)
        };
        assert_eq!(height(&mut app), None, "not measured yet");
        app.world_mut().resource_mut::<ModelTotals>().totals = Some(Totals {
            bounds: Some(Aabb {
                min: Vec3::splat(-3.0),
                max: Vec3::ONE,
            }),
            volume: 1.0,
        });
        assert_eq!(height(&mut app), Some(-5.0));
        app.world_mut().resource_mut::<ModelTotals>().totals = None;
        assert_eq!(height(&mut app), Some(-5.0), "measured again");
        app.insert_resource(ShowFloor(false));
        assert_eq!(height(&mut app), None, "switched off");
    }
}
