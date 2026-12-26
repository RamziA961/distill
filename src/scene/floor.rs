//! The floor: a grid under the model's lowest point, its lines in model units and at whole
//! multiples of their spacing. The lines spread out by tens as the camera backs off, and fade
//! with distance from what it looks at. It is seen only from above, so from below it does not
//! hide what the model stands on.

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
    camera::{CameraControls, MainCamera, orbit::OrbitCamera},
    editor::ModelTotals,
};

/// How far the floor reaches from what the camera looks at, in the camera's distances from it.
const REACH: f32 = 3.0;

/// The least space between lines, in the camera's distances from what it looks at: closer
/// ones have faded away.
const CLOSEST: f32 = 0.02;

/// Drawn before anything else see-through, such as the section plane, which is above it:
/// farther than the camera can be from anything.
const DRAWN_FIRST: f32 = -10_000.0;

/// Whether the floor is shown.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShowFloor(pub bool);

impl Default for ShowFloor {
    fn default() -> Self {
        Self(true)
    }
}

/// How far apart the floor's closest lines that can be seen well are, in model units.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct FloorSpacing(pub f32);

#[derive(Component)]
struct Floor;

/// Draws the floor's lines on a flat square, see-through between them.
#[derive(Asset, AsBindGroup, Clone, Debug, TypePath)]
struct FloorMaterial {
    #[uniform(0)]
    lines: Lines,
}

impl Material for FloorMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://distill/scene/floor.wesl".into()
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

/// Where the floor's lines are, in the world, along X and Z.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
struct Lines {
    /// Where the model's origin is, which the lines are counted from.
    origin: Vec2,
    /// What the floor fades with distance from, and how far away it is gone.
    center: Vec2,
    reach: f32,
    /// Between the closest lines. Those ten times as far apart stand out more.
    spacing: f32,
    /// How far the closest lines have faded, from 0 to 1, when the next take their place.
    faded: f32,
}

impl Lines {
    /// The lines for a model drawn as `model`, seen by a camera at `orbit`.
    fn new(model: &GlobalTransform, orbit: &OrbitCamera) -> Self {
        let scale = model.scale().x;
        // In powers of ten of a model unit.
        let closest = (orbit.distance * CLOSEST / scale).log10();
        Self {
            origin: model.translation().xz(),
            center: orbit.target.xz(),
            reach: orbit.distance * REACH,
            spacing: 10_f32.powf(closest.floor()) * scale,
            faded: closest - closest.floor(),
        }
    }

    /// Between the closest lines that have not mostly faded.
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
        // Framing what is shown leaves it out too, as it then has no bounds.
        NoFrustumCulling,
        NotShadowCaster,
    ));
}

/// Lays the floor under the open model, and around what the camera looks at. Under a model
/// with nothing solid yet it is at the origin's height.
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
    // The model last measured and its lowest point: kept while it is measured again.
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
    // Only a change marks it changed, as that sends it to the GPU again.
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

    /// Whatever units a model is in, its lines are whole powers of ten of them, and about as
    /// far apart in the view.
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

    /// Backing off fades the closest lines all the way before they are dropped.
    #[test]
    fn lines_fade_before_they_go() {
        let (before, after) = (lines(1.0, 49.9), lines(1.0, 50.1));
        assert!((after.spacing / before.spacing - 10.0).abs() < 1e-3);
        assert!(before.faded > 0.99 && after.faded < 0.01);
        assert!((before.seen_spacing() - after.seen_spacing()).abs() < 1e-3);
    }

    /// The floor is under the solid's lowest point, stays there while the model is measured
    /// again, and is hidden when switched off.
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
