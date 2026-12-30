//! `distill/render`: pictures of the scene without the editor, each from a camera of its own.

use bevy::{
    asset::RenderAssetUsages,
    camera::{RenderTarget, primitives::Aabb, visibility::RenderLayers},
    ecs::system::SystemParam,
    prelude::*,
    render::{
        render_resource::TextureFormat,
        renderer::{RenderDevice, RenderQueue},
        view::screenshot::{Screenshot as Capture, ScreenshotCaptured},
    },
};
use bevy_remote::{BrpError, BrpResult};
use distill_bevy::{FieldAt, RaymarchRenderTarget, SdfData, SdfPipeline, SectionPlane};
use distill_core::Field;
use distill_protocol::{Lighting, Region, RenderParams, Screenshot, Subject};
use serde_json::Value;

use super::{
    answer,
    capture::{Countdown, Shaders},
    invalid, parse, refused, save_png,
};
use crate::{
    measure::{read_field, region_box},
    output::new_output_dir,
    view::{
        camera::{MainCamera, orbit::OrbitCamera, views::world_box},
        lighting::studio,
        source_view::SourceView,
    },
};

mod close_up;

use close_up::close_up;

/// The largest width or height of a render, in pixels.
const MAX_SIDE: u32 = 4096;

/// The layers on which a subject is drawn in addition to the default one, so that a render can
/// draw it alone. On one of them, it is lit by the lights of the scene, and on the other by the
/// render's own lights.
#[derive(Clone, Copy)]
struct Layers {
    scene_lit: usize,
    camera_lit: usize,
}

const SOURCE: Layers = Layers {
    scene_lit: 1,
    camera_lit: 3,
};
/// The layers for the preview and its section.
const RESULT: Layers = Layers {
    scene_lit: 2,
    camera_lit: 4,
};

/// How far from the result the source mesh is drawn, along -X, as a multiple of its longest
/// side. This is far enough for it not to touch a result that has become larger by being turned
/// around its middle.
const SOURCE_APART: f32 = 1.5;

/// The colour of the source mesh. It is cooler than that of the result.
const SOURCE_COLOR: Color = Color::srgb(0.42, 0.52, 0.66);

/// The source mesh for renders. It is next to the result, while the window only shows one of the
/// two at a time.
#[derive(Component)]
pub(super) struct RenderedSource;

/// The window's source mesh when it has just been created, with what it draws and its parent.
type NewSource = (&'static SourceView, &'static ChildOf, &'static Mesh3d);

/// A new preview or section.
type NewResult = Or<(Added<RaymarchRenderTarget>, Added<SectionPlane>)>;
/// A light that has just been created, that lights the scene, and that has no layers of its own.
type NewSceneLight = (Added<DirectionalLight>, Without<RenderLayers>);

/// Prepares layers for renders, so that the camera of a render only sees its subject, without
/// the gizmos, and with the lights that were asked for. The result is drawn on its own layers in
/// addition to the default one. The source mesh is drawn a second time, next to the result, on
/// layers of its own. The lights of the scene are added to the layers that they should light.
/// The app's camera uses the default layer, so nothing changes for it.
pub(super) fn layer_subjects(
    mut commands: Commands,
    mut materials: ResMut<Assets<StandardMaterial>>,
    sources: Query<NewSource, Added<SourceView>>,
    results: Query<Entity, NewResult>,
    lights: Query<Entity, NewSceneLight>,
) {
    let layers = |of: Layers| RenderLayers::from_layers(&[0, of.scene_lit, of.camera_lit]);
    for (source, model, mesh) in &sources {
        commands.spawn((
            RenderedSource,
            model.clone(),
            mesh.clone(),
            // It is lit like the result, so that a picture shows how the two differ.
            MeshMaterial3d(materials.add(SOURCE_COLOR)),
            Transform::from_translation(-Vec3::X * SOURCE_APART * source.longest),
            RenderLayers::from_layers(&[SOURCE.scene_lit, SOURCE.camera_lit]),
            // Its parent, the model, is not drawn itself and is hidden.
            Visibility::Visible,
        ));
    }
    for entity in &results {
        commands.entity(entity).insert(layers(RESULT));
    }
    for entity in &lights {
        commands.entity(entity).insert(RenderLayers::from_layers(&[
            0,
            SOURCE.scene_lit,
            RESULT.scene_lit,
        ]));
    }
}

/// The camera of a render. Only one draws at a time, in the order in which they were asked for.
/// Otherwise, the lights of one render would also affect the picture of another.
#[derive(Component)]
pub(super) struct PendingRender {
    image: Handle<Image>,
    path: std::path::PathBuf,
    lighting: Lighting,
    /// How many renders were asked for before this one.
    turn: u64,
    stage: Stage,
}

/// How far a [`PendingRender`] has got.
enum Stage {
    Waiting,
    /// Drawing into its image, until it can be captured.
    Drawing(Countdown),
    Capturing,
}

/// Draws the renders one after another. Each is captured and written, and its camera is then
/// removed.
pub(super) fn capture_renders(
    mut commands: Commands,
    mut pending: Query<(Entity, &mut PendingRender, &mut Camera)>,
    shaders: Res<Shaders>,
) {
    // A render that has started stays the first in line until it has been written and removed.
    let first = (pending.iter_mut()).min_by_key(|(_, render, _)| render.turn);
    let Some((entity, mut render, mut camera)) = first else {
        return;
    };
    match &mut render.stage {
        Stage::Waiting => {
            camera.is_active = true;
            if render.lighting == Lighting::Camera {
                let lit = RenderLayers::from_layers(&[SOURCE.camera_lit, RESULT.camera_lit]);
                for light in studio() {
                    commands.spawn((light, lit.clone(), ChildOf(entity)));
                }
            }
            render.stage = Stage::Drawing(Countdown::default());
        }
        Stage::Drawing(countdown) => {
            if !countdown.is_over(&shaders) {
                return;
            }
            let path = render.path.clone();
            commands
                .spawn(Capture::image(render.image.clone()))
                .observe(
                    move |captured: On<ScreenshotCaptured>, mut commands: Commands| {
                        if let Err(error) = save_png(&captured.image, &path) {
                            error!("Cannot write the render {}: {error}", path.display());
                        }
                        commands.entity(entity).despawn();
                    },
                );
            render.stage = Stage::Capturing;
        }
        Stage::Capturing => {}
    }
}

/// The entity of the model, its pipeline and its result.
type Model = (Entity, &'static SdfPipeline, &'static SdfData);

/// The source mesh that is drawn next to the result, with its parent, its bounds and its
/// position.
type Source = (&'static ChildOf, &'static Aabb, &'static GlobalTransform);

/// A preview, and its transform from the model's space to the world.
type Preview = (&'static RaymarchRenderTarget, &'static GlobalTransform);

/// What a render can show.
#[derive(SystemParam)]
pub(super) struct Subjects<'w, 's> {
    models: Query<'w, 's, Model>,
    previews: Query<'w, 's, Preview>,
    sources: Query<'w, 's, Source, With<RenderedSource>>,
    device: Res<'w, RenderDevice>,
    queue: Res<'w, RenderQueue>,
}

/// The part of the world that a render shows, as boxes given by two of their corners.
struct Framed {
    /// The box that fills the picture.
    part: (Vec3, Vec3),
    /// The box around the whole subject. The camera stays outside it.
    whole: (Vec3, Vec3),
}

impl Framed {
    /// The part of `of` that is within `region`, both in the space of `place`, or `None` if
    /// there is nothing.
    fn new(
        of: impl Fn(&distill_core::Aabb) -> Option<distill_core::Aabb>,
        region: &Region,
        place: &GlobalTransform,
    ) -> Option<Self> {
        let in_world = |region| {
            let found = of(&region_box(region))?;
            Some(world_box(&Aabb::from_min_max(found.min, found.max), place))
        };
        Some(Self {
            part: in_world(region)?,
            whole: in_world(&Region::default())?,
        })
    }

    /// The box around both this and `other`.
    fn with(self, other: Self) -> Self {
        let around = |a: (Vec3, Vec3), b: (Vec3, Vec3)| (a.0.min(b.0), a.1.max(b.1));
        Self {
            part: around(self.part, other.part),
            whole: around(self.whole, other.whole),
        }
    }
}

impl Subjects<'_, '_> {
    /// Where `subject` is, and which part of it is within `region`.
    fn framed(&self, subject: Subject, region: &Region) -> Result<Framed, BrpError> {
        let model = self
            .models
            .iter()
            .next()
            .ok_or_else(|| refused("No object is open, or its field is not computed yet."))?;
        match subject {
            Subject::Source => self.source(model, region),
            Subject::Result => self.result(model, region),
            Subject::Both => Ok(self
                .result(model, region)?
                .with(self.source(model, region)?)),
        }
    }

    /// The solid that the preview shows. If its field cannot be read, for example because a step
    /// leaked past its bricks, this is the grid that it is on. A picture then helps to see why.
    fn result(
        &self,
        (model, pipeline, sdf): (Entity, &SdfPipeline, &SdfData),
        region: &Region,
    ) -> Result<Framed, BrpError> {
        let (_, place) = self
            .previews
            .iter()
            .find(|(target, _)| target.source_entity == model)
            .ok_or_else(|| refused("The result is not computed yet."))?;
        let at = pipeline.preview.map_or(FieldAt::Result, FieldAt::Step);
        let framed = match read_field(sdf, at, &self.device, &self.queue) {
            Ok(read) => {
                let field = Field::sparse(&read);
                Framed::new(|region| field.extent(region), region, place)
            }
            Err(_) => {
                let grid = sdf.grid.bounds();
                Framed::new(|region| shared(region, &grid), region, place)
            }
        };
        framed.ok_or_else(|| refused("There is no solid there to look at."))
    }

    /// The source mesh next to the result.
    fn source(
        &self,
        (model, ..): (Entity, &SdfPipeline, &SdfData),
        region: &Region,
    ) -> Result<Framed, BrpError> {
        let (_, bounds, place) = self
            .sources
            .iter()
            .find(|(of, ..)| of.parent() == model)
            .ok_or_else(|| refused("The object has no source mesh."))?;
        let bounds = distill_core::Aabb::new(bounds.min().into(), bounds.max().into());
        Framed::new(|region| shared(region, &bounds), region, place)
            .ok_or_else(|| refused("The source mesh does not reach there."))
    }
}

/// The part that is in both `a` and `b`, if they overlap.
fn shared(a: &distill_core::Aabb, b: &distill_core::Aabb) -> Option<distill_core::Aabb> {
    let shared = distill_core::Aabb::new(a.min.max(b.min), a.max.min(b.max));
    (!shared.is_empty()).then_some(shared)
}

pub(super) fn render(
    In(params): In<Option<Value>>,
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    subjects: Subjects,
    orbit: Single<&OrbitCamera, With<MainCamera>>,
    mut asked: Local<u64>,
) -> BrpResult {
    let RenderParams {
        path,
        subject,
        region,
        yaw,
        pitch,
        lighting,
        width,
        height,
    } = parse(params)?;
    let (width, height) = (width.unwrap_or(1024), height.unwrap_or(768));
    if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
        return Err(invalid(format!(
            "A render is 1 to {MAX_SIDE} pixels a side, not {width} by {height}."
        )));
    }
    let framed = subjects.framed(subject, &region.unwrap_or_default())?;
    let path = match path {
        Some(path) => path,
        None => new_output_dir("render")
            .map_err(BrpError::internal)?
            .join("render.png"),
    };

    let mut view = OrbitCamera {
        target: (framed.part.0 + framed.part.1) / 2.0,
        yaw: yaw.unwrap_or(orbit.yaw),
        pitch: pitch.unwrap_or(orbit.pitch),
        ..**orbit
    };
    let mut lens = PerspectiveProjection {
        aspect_ratio: width as f32 / height as f32,
        ..default()
    };
    let closeup = close_up(
        framed.part,
        framed.whole,
        view.rotation(),
        lens.fov,
        lens.aspect_ratio,
    );
    view.distance = closeup.distance;
    lens.fov = closeup.fov;

    let mut image = Image::new_target_texture(width, height, TextureFormat::Rgba8UnormSrgb, None);
    image.asset_usage = RenderAssetUsages::RENDER_WORLD;
    let image = images.add(image);
    let layer = |of: Layers| match lighting {
        Lighting::Camera => of.camera_lit,
        Lighting::Scene => of.scene_lit,
    };
    let turn = *asked;
    *asked += 1;
    commands.spawn((
        Camera3d::default(),
        Camera {
            is_active: false,
            ..default()
        },
        Projection::Perspective(lens),
        RenderTarget::Image(image.clone().into()),
        view.transform(),
        match subject {
            Subject::Source => RenderLayers::layer(layer(SOURCE)),
            Subject::Result => RenderLayers::layer(layer(RESULT)),
            Subject::Both => RenderLayers::from_layers(&[layer(SOURCE), layer(RESULT)]),
        },
        PendingRender {
            image,
            path: path.clone(),
            lighting,
            turn,
            stage: Stage::Waiting,
        },
    ));
    answer(Screenshot { path })
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    fn ask(world: &mut World, turn: u64) -> Entity {
        let pending = PendingRender {
            image: Handle::default(),
            path: "render.png".into(),
            lighting: Lighting::Camera,
            turn,
            stage: Stage::Waiting,
        };
        let camera = Camera {
            is_active: false,
            ..default()
        };
        world.spawn((pending, camera)).id()
    }

    /// If several renders are asked for at once, they draw one after another, each with only its
    /// own lights.
    #[test]
    fn renders_take_turns() {
        let mut world = World::new();
        world.insert_resource(Shaders::new(std::sync::mpsc::channel().1));
        let second = ask(&mut world, 1);
        let first = ask(&mut world, 0);
        let drawing = |world: &World, render| {
            let lights = world
                .get::<Children>(render)
                .map_or(0, |lights| lights.len());
            (world.get::<Camera>(render).unwrap().is_active, lights)
        };
        for _ in 0..10 {
            world.run_system_once(capture_renders).unwrap();
            assert_eq!(drawing(&world, first), (true, 3));
            assert_eq!(drawing(&world, second), (false, 0));
        }
        // This also happens once the picture has been written.
        world.despawn(first);
        world.run_system_once(capture_renders).unwrap();
        assert_eq!(drawing(&world, second), (true, 3));
        let mut lights = world.query::<&DirectionalLight>();
        assert_eq!(lights.iter(&world).count(), 3);
    }
}
