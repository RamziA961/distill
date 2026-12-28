//! Keeps the 3D view smooth while the camera moves. If frames take too long, the view is drawn with
//! fewer pixels, and stretched to its full size. Once the camera rests, it is drawn sharp again. The
//! editor around the view is always sharp.

use bevy::{
    asset::embedded_asset,
    camera::{MainPassResolutionOverride, Viewport},
    core_pipeline::fullscreen_material::{FullscreenMaterial, FullscreenMaterialPlugin},
    ecs::query::QueryItem,
    input::mouse::AccumulatedMouseScroll,
    prelude::*,
    render::{
        RenderApp, extract_component::ExtractComponent, render_resource::ShaderType,
        sync_component::SyncComponent,
    },
    shader::ShaderRef,
};

use movement::{Frame, Movement};

use super::camera::{CameraControls, MainCamera};
use crate::pace::Idle;

mod movement;

/// How large the pixels are that a camera draws, as the number of pixels of the view that each one
/// covers in both directions. At 1 the view is sharp. At 2 it is softer, and only a quarter of the
/// pixels are drawn. A camera without this always draws a sharp view.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PixelSize(pub(crate) u32);

impl PixelSize {
    const SHARP: Self = Self(1);
    const SOFTEST: Self = Self(4);

    /// The number of pixels to draw for a view of `size` pixels.
    fn drawn(self, size: UVec2) -> UVec2 {
        size.map(|side| side.div_ceil(self.0))
    }

    /// The next larger size, if there is one.
    fn softer(self) -> Self {
        Self((self.0 + 1).min(Self::SOFTEST.0))
    }
}

impl Default for PixelSize {
    fn default() -> Self {
        Self::SHARP
    }
}

/// Lowers the resolution of the [`MainCamera`] while it moves, if frames are slow.
pub(crate) struct ResolutionPlugin;

impl Plugin for ResolutionPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "stretch.wesl");
        app.add_plugins(FullscreenMaterialPlugin::<Stretch>::default())
            .register_required_components::<MainCamera, PixelSize>()
            .add_systems(Update, follow_the_camera.after(CameraControls));
    }
}

fn follow_the_camera(
    camera: Single<(&Transform, &mut PixelSize), With<MainCamera>>,
    time: Res<Time<Real>>,
    idle: Option<Res<Idle>>,
    buttons: Res<ButtonInput<MouseButton>>,
    scroll: Res<AccumulatedMouseScroll>,
    mut movement: Local<Movement>,
) {
    let (transform, mut pixels) = camera.into_inner();
    let now = movement.frame(Frame {
        camera: *transform,
        by_hand: buttons.get_pressed().len() > 0 || scroll.delta != Vec2::ZERO,
        took: time.delta(),
        waited: idle.is_some_and(|idle| idle.0),
    });
    pixels.set_if_neq(now);
}

/// Stretches what a camera with a [`PixelSize`] has drawn to the size of its view. This runs for a
/// sharp view too, where it changes nothing. Its shader is therefore ready before it is first needed.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, ShaderType)]
struct Stretch {
    /// The top left corner of the view, in pixels of the window. What is drawn starts there too.
    corner: Vec2,
    /// The size of the view, in pixels.
    size: Vec2,
    /// The size of what is drawn, in pixels.
    drawn: Vec2,
}

impl SyncComponent<RenderApp> for Stretch {
    type Target = (Self, MainPassResolutionOverride);
}

impl ExtractComponent<RenderApp> for Stretch {
    type QueryData = (&'static Camera, &'static PixelSize);
    type QueryFilter = ();
    type Out = (Self, MainPassResolutionOverride);

    fn extract_component(
        (camera, pixels): QueryItem<'_, '_, Self::QueryData>,
    ) -> Option<Self::Out> {
        let target = camera.physical_target_size()?;
        let mut view = camera.viewport.clone().unwrap_or(Viewport {
            physical_size: target,
            ..default()
        });
        // While the window is resized, the view can be larger than the window for a frame. Bevy
        // corrects this itself, but not if it is told how many pixels to draw.
        view.clamp_to_size(target);
        let drawn = pixels.drawn(view.physical_size);
        let stretch = Self {
            corner: view.physical_position.as_vec2(),
            size: view.physical_size.as_vec2(),
            drawn: drawn.as_vec2(),
        };
        Some((stretch, MainPassResolutionOverride(drawn)))
    }
}

impl FullscreenMaterial for Stretch {
    fn fragment_shader() -> ShaderRef {
        "embedded://distill/view/stretch.wesl".into()
    }
}
