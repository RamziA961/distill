//! Keeps the 3D view smooth while the camera moves. If frames take too long, the view is drawn with
//! half as many pixels in each direction, and stretched to its full size. Once the camera rests, it
//! is drawn sharp again. The editor around the view is always sharp.

use std::time::Duration;

use bevy::{
    asset::embedded_asset,
    camera::{MainPassResolutionOverride, Viewport},
    core_pipeline::fullscreen_material::{FullscreenMaterial, FullscreenMaterialPlugin},
    ecs::query::QueryItem,
    prelude::*,
    render::{
        RenderApp, extract_component::ExtractComponent, render_resource::ShaderType,
        sync_component::SyncComponent,
    },
    shader::ShaderRef,
};

use super::camera::{CameraControls, MainCamera};

/// A frame that takes longer than this is slow. At 60 frames per second, each takes 17 ms.
const SLOW_FRAME: Duration = Duration::from_millis(22);

/// How many frames have to be slow during one movement before the resolution is lowered. A single
/// slow frame often has another cause.
const SLOW_FRAMES: u32 = 3;

/// How long the camera has to be still before it counts as resting. It is long enough that the
/// view stays the same between the notches of a mouse wheel.
const REST: Duration = Duration::from_millis(200);

/// With how many pixels a camera draws. A camera without this always draws with all of them.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Resolution {
    /// One for each pixel of the view.
    #[default]
    Full,
    /// Half as many in each direction, so a quarter in total.
    Half,
}

impl Resolution {
    /// The number of pixels to draw for a view of `size` pixels.
    fn of(self, size: UVec2) -> UVec2 {
        match self {
            Self::Full => size,
            Self::Half => size.map(|side| side.div_ceil(2)),
        }
    }
}

/// Lowers the resolution of the [`MainCamera`] while it moves, if frames are slow.
pub(crate) struct ResolutionPlugin;

impl Plugin for ResolutionPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "stretch.wesl");
        app.add_plugins(FullscreenMaterialPlugin::<Stretch>::default())
            .register_required_components::<MainCamera, Resolution>()
            .add_systems(Update, follow_the_camera.after(CameraControls));
    }
}

fn follow_the_camera(
    camera: Single<(&Transform, &mut Resolution), With<MainCamera>>,
    time: Res<Time<Real>>,
    mut movement: Local<Movement>,
) {
    let (transform, mut resolution) = camera.into_inner();
    resolution.set_if_neq(movement.frame(*transform, time.delta()));
}

/// How the camera has moved, and how slow the frames were meanwhile.
#[derive(Default)]
struct Movement {
    /// Where the camera was in the last frame.
    last: Transform,
    /// How long the camera has been still, or `None` if it is resting.
    still: Option<Duration>,
    /// The number of slow frames in which the camera moved, since it last rested.
    slow: u32,
}

impl Movement {
    /// The resolution for a frame in which the camera is at `camera`. `took` is the time since the
    /// frame before.
    fn frame(&mut self, camera: Transform, took: Duration) -> Resolution {
        if camera != self.last {
            // The time before the first frame of a movement does not count. While nothing changes,
            // the app waits between frames.
            if self.still.is_some() && took > SLOW_FRAME {
                self.slow += 1;
            }
            self.last = camera;
            self.still = Some(Duration::ZERO);
        } else {
            self.still = (self.still.map(|still| still + took)).filter(|still| *still < REST);
        }
        if self.still.is_none() {
            self.slow = 0;
        }
        if self.slow >= SLOW_FRAMES {
            Resolution::Half
        } else {
            Resolution::Full
        }
    }
}

/// Stretches what a camera with a [`Resolution`] has drawn to the size of its view. This runs at
/// full resolution too, where it changes nothing. Its shader is therefore ready before it is first
/// needed.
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
    type QueryData = (&'static Camera, &'static Resolution);
    type QueryFilter = ();
    type Out = (Self, MainPassResolutionOverride);

    fn extract_component(
        (camera, resolution): QueryItem<'_, '_, Self::QueryData>,
    ) -> Option<Self::Out> {
        let target = camera.physical_target_size()?;
        let mut view = camera.viewport.clone().unwrap_or(Viewport {
            physical_size: target,
            ..default()
        });
        // While the window is resized, the view can be larger than the window for a frame. Bevy
        // corrects this itself, but not if it is told how many pixels to draw.
        view.clamp_to_size(target);
        let drawn = resolution.of(view.physical_size);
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

#[cfg(test)]
mod tests {
    use super::*;

    const FAST: Duration = Duration::from_millis(16);
    const SLOW: Duration = Duration::from_millis(33);
    const IDLE: Duration = Duration::from_millis(100);

    /// The resolutions of `frames` frames that take `took` each. The camera moves in each of them if
    /// `moves` is true.
    fn frames(
        movement: &mut Movement,
        frames: usize,
        moves: bool,
        took: Duration,
    ) -> Vec<Resolution> {
        (0..frames)
            .map(|_| {
                let step = if moves { Vec3::X } else { Vec3::ZERO };
                let camera = Transform::from_translation(movement.last.translation + step);
                movement.frame(camera, took)
            })
            .collect()
    }

    #[test]
    fn a_slow_movement_is_drawn_with_fewer_pixels_until_the_camera_rests() {
        use Resolution::{Full, Half};
        let mut movement = Movement::default();
        // The wait before the first frame does not count.
        assert_eq!(frames(&mut movement, 1, true, IDLE), [Full]);
        assert_eq!(frames(&mut movement, 3, true, SLOW), [Full, Full, Half]);
        // It is not sharp again as soon as frames are fast, or the view would flicker.
        assert_eq!(frames(&mut movement, 3, true, FAST), [Half; 3]);
        // A short pause is not a rest.
        assert_eq!(frames(&mut movement, 5, false, FAST), [Half; 5]);
        assert_eq!(frames(&mut movement, 1, true, FAST), [Half]);
        let resting = frames(&mut movement, 13, false, FAST);
        assert_eq!(resting[11..], [Half, Full]);
        // The next movement starts sharp.
        assert_eq!(frames(&mut movement, 3, true, SLOW), [Full; 3]);
    }

    #[test]
    fn a_fast_movement_and_a_single_jump_are_sharp() {
        let mut movement = Movement::default();
        let mut all = frames(&mut movement, 100, true, FAST);
        all.extend(frames(&mut movement, 100, false, IDLE));
        // An agent moves the camera in one go, and may take a picture right after.
        all.extend(frames(&mut movement, 1, true, IDLE));
        all.extend(frames(&mut movement, 10, false, SLOW));
        assert!(all.iter().all(|resolution| *resolution == Resolution::Full));
    }
}
