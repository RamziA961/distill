//! Looking at the scene without the editor: renders from a camera of their own, and how
//! the preview draws the result.

use bevy::{
    asset::RenderAssetUsages,
    camera::{RenderTarget, primitives::Aabb, visibility::RenderLayers},
    prelude::*,
    remote::{BrpError, BrpResult},
    render::{
        render_resource::TextureFormat,
        view::screenshot::{Screenshot as Capture, ScreenshotCaptured},
    },
};
use distill_bevy::{
    PreviewView, RaymarchRenderTarget, SdfPipeline, SectionAxis, SectionPlane, SectionView,
    ThinWalls,
};
use distill_protocol::{
    Axis, PreviewMode, RenderParams, Screenshot, SectionParams, SectionState, Subject, ViewParams,
    ViewState,
};
use serde_json::Value;

use super::{answer, invalid, parse, refused, save_png};
use crate::{
    camera::{
        marker::CameraMarkerPrimary,
        orbit::OrbitCamera,
        systems::views::{framing, world_box},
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

/// The model's entity, and its mesh's bounds in its own space.
type Model = (Entity, &'static Aabb);

/// The source mesh drawn beside the result: whose it is, its bounds and where.
type Source = (&'static ChildOf, &'static Aabb, &'static GlobalTransform);

/// A preview, and where it draws the model's space.
type Preview = (&'static RaymarchRenderTarget, &'static GlobalTransform);

pub(super) fn render(
    In(params): In<Option<Value>>,
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    models: Query<Model, With<SdfPipeline>>,
    previews: Query<Preview>,
    sources: Query<Source, With<SourceView>>,
    camera: Single<(&OrbitCamera, &Projection), With<CameraMarkerPrimary>>,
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
    let (model, aabb) = models
        .iter()
        .next()
        .ok_or_else(|| refused("No object is open."))?;
    // The result is framed on the mesh's bounds where the preview draws them, not on the
    // grid, which pads them.
    let result = previews
        .iter()
        .find(|(target, _)| target.source_entity == model)
        .map(|(_, transform)| world_box(aabb, transform));
    // Drawn, and so a render's subject, only with the `distill-dev` feature.
    let source = sources
        .iter()
        .find(|(of, ..)| of.parent() == model)
        .map(|(_, aabb, transform)| world_box(aabb, transform));
    let not_computed = || refused("The result is not computed yet.");
    let not_drawn = || refused("The source mesh is drawn only with the distill-dev feature.");
    let (min, max) = match subject {
        Subject::Source => source.ok_or_else(not_drawn)?,
        Subject::Result => result.ok_or_else(not_computed)?,
        Subject::Both => {
            let result = result.ok_or_else(not_computed)?;
            let source = source.ok_or_else(not_drawn)?;
            (source.0.min(result.0), source.1.max(result.1))
        }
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

    let path = match path {
        Some(path) => path,
        None => new_output_dir("render")
            .map_err(BrpError::internal)?
            .join("render.png"),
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

pub(super) fn view(
    In(params): In<Option<Value>>,
    mut mode: ResMut<PreviewView>,
    mut section: ResMut<SectionView>,
    mut thin: ResMut<ThinWalls>,
) -> BrpResult {
    let ViewParams {
        mode: new_mode,
        section: new_section,
        thin_wall,
    } = parse(params)?;
    // Everything is checked before anything changes, so a call that fails changes nothing.
    if thin_wall.is_some_and(|threshold| !(threshold.is_finite() && threshold > 0.0)) {
        return Err(invalid(
            "A thin wall's thickness is more than zero, in model units.".into(),
        ));
    }
    let mut changed = *section;
    if let Some(SectionParams {
        enabled,
        axis,
        direction,
        flipped,
        position,
    }) = new_section
    {
        if position.is_some_and(|position| !(0.0..=1.0).contains(&position)) {
            return Err(invalid(
                "A section's position is from 0 to 1 across the grid.".into(),
            ));
        }
        let direction = match direction.map(Vec3::from_array) {
            Some(direction) => Some(direction.try_normalize().ok_or_else(|| {
                invalid("A section's direction must be a vector that is not zero.".into())
            })?),
            None => None,
        };
        changed.enabled = enabled.unwrap_or(changed.enabled);
        changed.flipped = flipped.unwrap_or(changed.flipped);
        changed.position = position.unwrap_or(changed.position);
        if let Some(axis) = axis {
            changed.direction = match axis {
                Axis::X => SectionAxis::X,
                Axis::Y => SectionAxis::Y,
                Axis::Z => SectionAxis::Z,
            }
            .unit();
        }
        if let Some(direction) = direction {
            changed.direction = direction;
        }
    }

    if thin_wall.is_some() && thin.threshold != thin_wall {
        thin.threshold = thin_wall;
    }
    if let Some(new_mode) = new_mode {
        let new_mode = match new_mode {
            PreviewMode::Shaded => PreviewView::Shaded,
            PreviewMode::StepCount => PreviewView::StepCount,
            PreviewMode::ThinWalls => PreviewView::ThinWalls,
            PreviewMode::Sign => PreviewView::Sign,
        };
        if *mode != new_mode {
            *mode = new_mode;
        }
    }
    if *section != changed {
        *section = changed;
    }
    answer(ViewState {
        mode: match *mode {
            PreviewView::Shaded => PreviewMode::Shaded,
            PreviewView::StepCount => PreviewMode::StepCount,
            PreviewView::ThinWalls => PreviewMode::ThinWalls,
            PreviewView::Sign => PreviewMode::Sign,
        },
        section: SectionState {
            enabled: section.enabled,
            axis: section.axis().map(|axis| match axis {
                SectionAxis::X => Axis::X,
                SectionAxis::Y => Axis::Y,
                SectionAxis::Z => Axis::Z,
            }),
            direction: section.direction.to_array(),
            flipped: section.flipped,
            position: section.position,
        },
        thin_wall: thin.threshold,
    })
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use serde_json::json;

    use super::*;

    fn world() -> World {
        let mut world = World::new();
        world.init_resource::<PreviewView>();
        world.init_resource::<SectionView>();
        world.insert_resource(ThinWalls {
            threshold: Some(0.5),
        });
        world
    }

    #[test]
    fn a_view_call_that_fails_changes_nothing() {
        let mut world = world();
        let params = json!({
            "mode": "thin_walls",
            "thin_wall": 2.0,
            "section": {"enabled": true, "position": 1.5},
        });
        let result = world.run_system_once_with(view, Some(params)).unwrap();
        assert!(result.is_err());
        assert_eq!(*world.resource::<PreviewView>(), PreviewView::default());
        assert_eq!(*world.resource::<SectionView>(), SectionView::default());
        assert_eq!(world.resource::<ThinWalls>().threshold, Some(0.5));
    }

    #[test]
    fn a_view_call_that_succeeds_changes_everything_it_names() {
        let mut world = world();
        let params = json!({
            "mode": "thin_walls",
            "thin_wall": 2.0,
            "section": {"enabled": true, "position": 0.25},
        });
        let result = world.run_system_once_with(view, Some(params)).unwrap();
        assert!(result.is_ok());
        assert_eq!(*world.resource::<PreviewView>(), PreviewView::ThinWalls);
        let section = world.resource::<SectionView>();
        assert!(section.enabled);
        assert_eq!(section.position, 0.25);
        assert_eq!(world.resource::<ThinWalls>().threshold, Some(2.0));
    }
}
