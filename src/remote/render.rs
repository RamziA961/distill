//! `distill/render`: pictures of the scene without the editor, from a camera of their own.

use bevy::{
    asset::RenderAssetUsages,
    camera::{RenderTarget, primitives::Aabb, visibility::RenderLayers},
    ecs::system::SystemParam,
    prelude::*,
    remote::{BrpError, BrpResult},
    render::{
        render_resource::TextureFormat,
        renderer::{RenderDevice, RenderQueue},
        view::screenshot::{Screenshot as Capture, ScreenshotCaptured},
    },
};
use distill_bevy::{FieldAt, RaymarchRenderTarget, SdfData, SdfPipeline, SectionPlane};
use distill_core::Field;
use distill_protocol::{Lighting, Region, RenderParams, Screenshot, Subject};
use serde_json::Value;

use super::{answer, invalid, parse, refused, save_png};
use crate::{
    camera::{MainCamera, orbit::OrbitCamera, views::world_box},
    lighting::studio,
    measure::{read_field, region_box},
    output::new_output_dir,
    source_view::SourceView,
};

mod close_up;

use close_up::close_up;

/// The largest side a render may have, in pixels.
const MAX_SIDE: u32 = 4096;

/// Frames a render's camera draws before its image is captured. A new image reaches the
/// GPU a frame after it is made, and a capture asked for before then is dropped.
const FRAMES_BEFORE_CAPTURE: u8 = 3;

/// The layers a subject is also drawn on, so a render can draw it alone: one lit by the
/// scene's lights and one by a render's own.
#[derive(Clone, Copy)]
struct Layers {
    scene_lit: usize,
    camera_lit: usize,
}

const SOURCE: Layers = Layers {
    scene_lit: 1,
    camera_lit: 3,
};
/// The preview and its section.
const RESULT: Layers = Layers {
    scene_lit: 2,
    camera_lit: 4,
};

/// How far the source mesh is drawn from the result, along -X, in lengths of its longest
/// side: far enough that a result grown by a turn about the middle stays clear of it.
const SOURCE_APART: f32 = 1.5;

/// The source mesh as renders see it: beside the result, where the window shows one in the
/// other's place.
#[derive(Component)]
pub(super) struct RenderedSource;

/// The window's source mesh, just made: what it draws, and whose child it is.
type NewSource = (
    &'static SourceView,
    &'static ChildOf,
    &'static Mesh3d,
    &'static MeshMaterial3d<StandardMaterial>,
);

/// A new preview or section.
type NewResult = Or<(Added<RaymarchRenderTarget>, Added<SectionPlane>)>;
/// A light just made that lights the scene, and is on no layer of its own.
type NewSceneLight = (Added<DirectionalLight>, Without<RenderLayers>);

/// Draws the result on layers of its own as well as the default one, and the source mesh
/// again, beside it, on layers of its own, and puts the scene's lights on those they light, so a render's camera sees only its
/// subject, without the gizmos, by the lights it asks for. The app's camera, on the default
/// layer, sees them as before.
pub(super) fn layer_subjects(
    mut commands: Commands,
    sources: Query<NewSource, Added<SourceView>>,
    results: Query<Entity, NewResult>,
    lights: Query<Entity, NewSceneLight>,
) {
    let layers = |of: Layers| RenderLayers::from_layers(&[0, of.scene_lit, of.camera_lit]);
    for (source, model, mesh, material) in &sources {
        commands.spawn((
            RenderedSource,
            model.clone(),
            mesh.clone(),
            material.clone(),
            Transform::from_translation(-Vec3::X * SOURCE_APART * source.longest),
            RenderLayers::from_layers(&[SOURCE.scene_lit, SOURCE.camera_lit]),
            // Its model, which is not drawn itself, is hidden.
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

/// A render's camera. One draws at a time, in the order they were asked for, as the lights
/// one brings would light another's picture.
#[derive(Component)]
pub(super) struct PendingRender {
    image: Handle<Image>,
    path: std::path::PathBuf,
    lighting: Lighting,
    /// How many renders were asked for before it.
    turn: u64,
    stage: Stage,
}

/// How far a [`PendingRender`] is.
enum Stage {
    Waiting,
    /// Drawing into its image, with this many frames to go before it is captured.
    Drawing(u8),
    Capturing,
}

/// Draws each render in its turn, captures it, writes it, and removes its camera.
pub(super) fn capture_renders(
    mut commands: Commands,
    mut pending: Query<(Entity, &mut PendingRender, &mut Camera)>,
) {
    // One started stays the first in turn until it is written and gone.
    let first = (pending.iter_mut()).min_by_key(|(_, render, _)| render.turn);
    let Some((entity, mut render, mut camera)) = first else {
        return;
    };
    match render.stage {
        Stage::Waiting => {
            camera.is_active = true;
            if render.lighting == Lighting::Camera {
                let lit = RenderLayers::from_layers(&[SOURCE.camera_lit, RESULT.camera_lit]);
                for light in studio() {
                    commands.spawn((light, lit.clone(), ChildOf(entity)));
                }
            }
            render.stage = Stage::Drawing(FRAMES_BEFORE_CAPTURE);
        }
        Stage::Drawing(0) => {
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
        Stage::Drawing(frames) => render.stage = Stage::Drawing(frames - 1),
        Stage::Capturing => {}
    }
}

/// The model's entity, its pipeline and its result.
type Model = (Entity, &'static SdfPipeline, &'static SdfData);

/// The source mesh drawn beside the result: whose it is, its bounds and where.
type Source = (&'static ChildOf, &'static Aabb, &'static GlobalTransform);

/// A preview, and where it draws the model's space.
type Preview = (&'static RaymarchRenderTarget, &'static GlobalTransform);

/// What a render can be of.
#[derive(SystemParam)]
pub(super) struct Subjects<'w, 's> {
    models: Query<'w, 's, Model>,
    previews: Query<'w, 's, Preview>,
    sources: Query<'w, 's, Source, With<RenderedSource>>,
    device: Res<'w, RenderDevice>,
    queue: Res<'w, RenderQueue>,
}

/// What a render frames, as boxes in the world given by their corners.
struct Framed {
    /// What fills the picture.
    part: (Vec3, Vec3),
    /// All of the subject, which the camera stands clear of.
    whole: (Vec3, Vec3),
}

impl Framed {
    /// What `of` holds in `region`, both in the space of `place`; none if nothing.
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

    /// Both this and `other`.
    fn with(self, other: Self) -> Self {
        let around = |a: (Vec3, Vec3), b: (Vec3, Vec3)| (a.0.min(b.0), a.1.max(b.1));
        Self {
            part: around(self.part, other.part),
            whole: around(self.whole, other.whole),
        }
    }
}

impl Subjects<'_, '_> {
    /// Where `subject` is, and what of it lies in `region`.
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

    /// The solid the preview shows, or the grid it is on while its field cannot be read, as
    /// when a step leaked past its bricks: a picture then helps to see why.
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

    /// The source mesh, beside the result.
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

/// The box both `a` and `b` hold, if they meet.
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

    /// Renders asked for together draw one after another, each by its own lights alone.
    #[test]
    fn renders_take_turns() {
        let mut world = World::new();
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
        // As once its picture is written.
        world.despawn(first);
        world.run_system_once(capture_renders).unwrap();
        assert_eq!(drawing(&world, second), (true, 3));
        let mut lights = world.query::<&DirectionalLight>();
        assert_eq!(lights.iter(&world).count(), 3);
    }
}
