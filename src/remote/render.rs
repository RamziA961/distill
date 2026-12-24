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
use distill_protocol::{Region, RenderParams, Screenshot, Subject};
use serde_json::Value;

use super::{answer, invalid, parse, refused, save_png};
use crate::{
    camera::{MainCamera, orbit::OrbitCamera, views::world_box},
    measure::{read_field, region_box},
    object::SourceView,
    output::new_output_dir,
};

mod close_up;

use close_up::close_up;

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
    /// Drawn, and so a render's subject, only with the `distill-dev` feature.
    sources: Query<'w, 's, Source, With<SourceView>>,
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
            .ok_or_else(|| {
                refused(
                    "No source mesh is drawn: the object has none, or the app was built without \
                     the distill-dev feature.",
                )
            })?;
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
) -> BrpResult {
    let RenderParams {
        path,
        subject,
        region,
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
    commands.spawn((
        Camera3d::default(),
        Projection::Perspective(lens),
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
