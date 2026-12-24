//! `distill/render`: pictures of the scene without the editor, from a camera of their own.

use bevy::{
    asset::RenderAssetUsages,
    camera::{RenderTarget, primitives::Aabb, visibility::RenderLayers},
    ecs::system::SystemParam,
    prelude::*,
    remote::{BrpError, BrpResult},
    render::{
        render_resource::TextureFormat,
        view::screenshot::{Screenshot as Capture, ScreenshotCaptured},
    },
};
use distill_bevy::{FieldSource, RaymarchRenderTarget, SdfData, SdfPipeline, SectionPlane};
use distill_protocol::{RenderParams, Screenshot, Subject};
use serde_json::Value;

use super::{answer, invalid, parse, refused, save_png};
use crate::{
    camera::{
        MainCamera,
        orbit::OrbitCamera,
        views::{framing, world_box},
    },
    object::SourceView,
    output::new_output_dir,
};

/// The largest side a render may have, in pixels.
const MAX_SIDE: u32 = 4096;

/// Frames a render's camera draws before its image is captured. A new image reaches the
/// GPU a frame after it is made, and a capture asked for before then is dropped.
const FRAMES_BEFORE_CAPTURE: u8 = 3;

/// The layer the source mesh is also drawn on, so a render can draw it alone.
const SOURCE_LAYER: usize = 1;
/// The layer the result is also drawn on: the preview and its section.
const RESULT_LAYER: usize = 2;

/// A new preview or section.
type NewResult = Or<(Added<RaymarchRenderTarget>, Added<SectionPlane>)>;
/// A new light.
type NewLight = Or<(Added<PointLight>, Added<DirectionalLight>)>;

/// Draws the source mesh and the result each on a layer of its own as well as the default
/// one, and lights every layer, so a render's camera sees only its subject, without the
/// gizmos. The app's camera, on the default layer, sees them as before.
pub(super) fn layer_subjects(
    mut commands: Commands,
    sources: Query<Entity, Added<SourceView>>,
    results: Query<Entity, NewResult>,
    lights: Query<Entity, NewLight>,
) {
    let layers = |layer| RenderLayers::from_layers(&[0, layer]);
    for entity in &sources {
        commands.entity(entity).insert(layers(SOURCE_LAYER));
    }
    for entity in &results {
        commands.entity(entity).insert(layers(RESULT_LAYER));
    }
    for entity in &lights {
        commands
            .entity(entity)
            .insert(RenderLayers::from_layers(&[0, SOURCE_LAYER, RESULT_LAYER]));
    }
}

/// A render's camera, waiting to draw into its image before the image is captured.
#[derive(Component)]
pub(super) struct PendingRender {
    image: Handle<Image>,
    path: std::path::PathBuf,
    frames: u8,
}

/// Captures each render once its camera has drawn, writes it, and removes the camera.
pub(super) fn capture_renders(
    mut commands: Commands,
    mut pending: Query<(Entity, &mut PendingRender)>,
) {
    for (camera, mut render) in pending.iter_mut() {
        if render.frames > 0 {
            render.frames -= 1;
            continue;
        }
        let path = render.path.clone();
        commands.entity(camera).remove::<PendingRender>();
        commands
            .spawn(Capture::image(render.image.clone()))
            .observe(
                move |captured: On<ScreenshotCaptured>, mut commands: Commands| {
                    if let Err(error) = save_png(&captured.image, &path) {
                        error!("Cannot write the render {}: {error}", path.display());
                    }
                    commands.entity(camera).despawn();
                },
            );
    }
}

/// The model's entity, its mesh's bounds in its own space, what its field starts from, and
/// its result.
type Model = (
    Entity,
    &'static Aabb,
    Option<&'static FieldSource>,
    Option<&'static SdfData>,
);

/// The source mesh drawn beside the result: whose it is, its bounds and where.
type Source = (&'static ChildOf, &'static Aabb, &'static GlobalTransform);

/// A preview, and where it draws the model's space.
type Preview = (&'static RaymarchRenderTarget, &'static GlobalTransform);

/// What a render can be of.
#[derive(SystemParam)]
pub(super) struct Subjects<'w, 's> {
    models: Query<'w, 's, Model, With<SdfPipeline>>,
    previews: Query<'w, 's, Preview>,
    /// Drawn, and so a render's subject, only with the `distill-dev` feature.
    sources: Query<'w, 's, Source, With<SourceView>>,
}

impl Subjects<'_, '_> {
    /// The corners of the box around `subject` in the world.
    fn bounds(&self, subject: Subject) -> Result<(Vec3, Vec3), BrpError> {
        let (model, aabb, from, sdf) = self
            .models
            .iter()
            .next()
            .ok_or_else(|| refused("No object is open."))?;
        // On the mesh's bounds where the preview draws them, not on the grid, which pads
        // them. With no mesh, on the grid, as shapes can be anywhere in it.
        let framed = match (from, sdf) {
            (Some(FieldSource::Blank(_)), Some(sdf)) => {
                let grid = sdf.grid.bounds();
                Aabb::from_min_max(grid.min, grid.max)
            }
            _ => *aabb,
        };
        let result = || {
            self.previews
                .iter()
                .find(|(target, _)| target.source_entity == model)
                .map(|(_, transform)| world_box(&framed, transform))
                .ok_or_else(|| refused("The result is not computed yet."))
        };
        let source = || {
            self.sources
                .iter()
                .find(|(of, ..)| of.parent() == model)
                .map(|(_, aabb, transform)| world_box(aabb, transform))
                .ok_or_else(|| {
                    refused(
                        "No source mesh is drawn: the object has none, or the app was built \
                         without the distill-dev feature.",
                    )
                })
        };
        match subject {
            Subject::Source => source(),
            Subject::Result => result(),
            Subject::Both => {
                let (result, source) = (result()?, source()?);
                Ok((source.0.min(result.0), source.1.max(result.1)))
            }
        }
    }
}

pub(super) fn render(
    In(params): In<Option<Value>>,
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    subjects: Subjects,
    camera: Single<(&OrbitCamera, &Projection), With<MainCamera>>,
) -> BrpResult {
    let RenderParams {
        path,
        subject,
        yaw,
        pitch,
        width,
        height,
    } = parse(params)?;
    let (width, height) = (width.unwrap_or(1024), height.unwrap_or(768));
    if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
        return Err(invalid(format!(
            "A render is 1 to {MAX_SIDE} pixels a side, not {width} by {height}."
        )));
    }
    let (min, max) = subjects.bounds(subject)?;
    let path = match path {
        Some(path) => path,
        None => new_output_dir("render")
            .map_err(BrpError::internal)?
            .join("render.png"),
    };

    let (orbit, projection) = *camera;
    let projection = match projection {
        Projection::Perspective(perspective) => Projection::Perspective(PerspectiveProjection {
            aspect_ratio: width as f32 / height as f32,
            ..perspective.clone()
        }),
        other => other.clone(),
    };
    let (target, distance) = framing(min, max, &projection);
    let view = OrbitCamera {
        target,
        distance,
        yaw: yaw.unwrap_or(orbit.yaw),
        pitch: pitch.unwrap_or(orbit.pitch),
    };

    let mut image = Image::new_target_texture(width, height, TextureFormat::Rgba8UnormSrgb, None);
    image.asset_usage = RenderAssetUsages::RENDER_WORLD;
    let image = images.add(image);
    commands.spawn((
        Camera3d::default(),
        projection,
        RenderTarget::Image(image.clone().into()),
        view.transform(),
        match subject {
            Subject::Source => RenderLayers::layer(SOURCE_LAYER),
            Subject::Result => RenderLayers::layer(RESULT_LAYER),
            Subject::Both => RenderLayers::from_layers(&[SOURCE_LAYER, RESULT_LAYER]),
        },
        PendingRender {
            image,
            path: path.clone(),
            frames: FRAMES_BEFORE_CAPTURE,
        },
    ));
    answer(Screenshot { path })
}
