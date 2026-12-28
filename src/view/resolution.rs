//! Keeps the 3D view smooth while the camera moves. If frames take too long, the view is drawn with
//! fewer pixels, and stretched to its full size. Once the camera rests, it is drawn sharp again. The
//! editor around the view is always sharp.

use std::{collections::VecDeque, time::Duration};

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

use super::camera::{CameraControls, MainCamera};
use crate::pace::Idle;

/// A frame that takes longer than this is slow. At 60 frames per second, each takes 17 ms.
const SLOW_FRAME: Duration = Duration::from_millis(22);

/// How much time slow frames may take during a movement before the resolution is lowered. This is
/// three frames that are just too slow, or a single one that is much too slow.
const PATIENCE: Duration = Duration::from_millis(66);

/// How many frames after a change of the resolution still show how long the frames before it took.
/// The GPU works a little behind the app.
const DELAY: u32 = 2;

/// From how many sharp frames to tell how long one takes. A few that took long for another reason,
/// such as a model that was being opened, then make no difference.
const REMEMBERED: usize = 9;

/// How long the camera has to be still before it counts as resting. It is long enough that the
/// view stays the same between the notches of a mouse wheel.
const REST: Duration = Duration::from_millis(200);

/// With how many pixels a camera draws. A camera without this always draws with all of them.
///
/// This is the size of the squares of the view for which a single pixel is drawn. At 1, every
/// pixel of the view is drawn. At 2, it is a quarter of them.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Resolution(pub(crate) u32);

impl Resolution {
    const SHARP: Self = Self(1);
    const SOFTEST: Self = Self(4);

    /// The number of pixels to draw for a view of `size` pixels.
    fn of(self, size: UVec2) -> UVec2 {
        size.map(|side| side.div_ceil(self.0))
    }

    /// The highest resolution at which frames should not be slow, if sharp ones take `sharp`.
    fn for_sharp_frames_of(sharp: Duration) -> Self {
        (Self::SHARP.0..Self::SOFTEST.0)
            .map(Self)
            .find(|soft| sharp / soft.0.pow(2) <= SLOW_FRAME)
            .unwrap_or(Self::SOFTEST)
    }

    fn lower(self) -> Self {
        Self((self.0 + 1).min(Self::SOFTEST.0))
    }
}

impl Default for Resolution {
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
            .register_required_components::<MainCamera, Resolution>()
            .add_systems(Update, follow_the_camera.after(CameraControls));
    }
}

fn follow_the_camera(
    camera: Single<(&Transform, &mut Resolution), With<MainCamera>>,
    time: Res<Time<Real>>,
    idle: Option<Res<Idle>>,
    buttons: Res<ButtonInput<MouseButton>>,
    scroll: Res<AccumulatedMouseScroll>,
    mut movement: Local<Movement>,
) {
    let (transform, mut resolution) = camera.into_inner();
    let now = movement.frame(Frame {
        camera: *transform,
        by_hand: buttons.get_pressed().len() > 0 || scroll.delta != Vec2::ZERO,
        took: time.delta(),
        waited: idle.is_some_and(|idle| idle.0),
    });
    resolution.set_if_neq(now);
}

/// What there is to know about a frame before it is drawn.
#[derive(Clone, Copy)]
struct Frame {
    camera: Transform,
    /// Whether the user holds a mouse button or turns the wheel.
    by_hand: bool,
    /// The time since the frame before.
    took: Duration,
    /// Whether the app waited during that time because nothing changed. The time then does not say
    /// how long drawing took.
    waited: bool,
}

/// How the camera moves, and how long frames take.
///
/// While the camera rests, the view is drawn sharp, which shows how long that takes. The next
/// movement can then start at the right resolution. If its frames are slow all the same, the
/// resolution is lowered further.
#[derive(Default)]
struct Movement {
    /// Where the camera was in the last frame.
    last: Transform,
    /// The time since the camera last changed its place, or `None` if it is resting.
    still: Option<Duration>,
    /// The resolution during this movement, or `None` if there is none.
    moving: Option<Resolution>,
    /// The resolution at the end of the last movement.
    before: Resolution,
    /// How much time slow frames have taken at this resolution.
    slow: Duration,
    /// How long the last sharp frames took since the camera came to rest, up to [`REMEMBERED`].
    sharp: VecDeque<Duration>,
    /// The number of coming frames whose time does not count yet.
    unsure: u32,
}

impl Movement {
    /// The resolution at which to draw `frame`.
    fn frame(&mut self, frame: Frame) -> Resolution {
        if self.unsure > 0 {
            self.unsure -= 1;
        } else if !frame.waited {
            self.learn(frame.took);
        }

        if frame.camera != self.last {
            // If the camera only jumps once, as when an agent moves it, the view stays sharp.
            if self.moving.is_none() && (frame.by_hand || self.still.is_some()) {
                self.start();
            }
            self.last = frame.camera;
            self.still = Some(Duration::ZERO);
        } else if let Some(still) = &mut self.still {
            // The user may pause with the button held, and then go on.
            *still = if frame.by_hand {
                Duration::ZERO
            } else {
                *still + frame.took
            };
            if *still >= REST {
                self.rest();
            }
        }
        self.moving.unwrap_or_default()
    }

    /// Takes into account that a frame took `took`.
    fn learn(&mut self, took: Duration) {
        let Some(resolution) = self.moving else {
            self.sharp.truncate(REMEMBERED - 1);
            self.sharp.push_front(took);
            return;
        };
        if took > SLOW_FRAME {
            self.slow += took;
        }
        if self.slow >= PATIENCE {
            self.change_to(Some(resolution.lower()));
        }
    }

    fn start(&mut self) {
        let mut sharp = Vec::from_iter(self.sharp.iter().copied());
        sharp.sort();
        // If the camera did not rest for long enough to know, go on as before.
        let resolution = (sharp.get(sharp.len() / 2)).map_or(self.before, |middle| {
            Resolution::for_sharp_frames_of(*middle)
        });
        self.change_to(Some(resolution));
    }

    fn rest(&mut self) {
        self.still = None;
        if let Some(resolution) = self.moving {
            self.before = resolution;
            self.sharp.clear();
            self.change_to(None);
        }
    }

    fn change_to(&mut self, moving: Option<Resolution>) {
        if moving.unwrap_or_default() != self.moving.unwrap_or_default() {
            self.unsure = DELAY;
        }
        self.moving = moving;
        self.slow = Duration::ZERO;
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

    /// A computer that needs `sharp` to draw every pixel of the view, and less for fewer. The
    /// display refreshes 60 times per second.
    struct Computer {
        movement: Movement,
        sharp: Duration,
        /// How long the frame that was drawn last takes.
        drawing: Duration,
    }

    impl Computer {
        fn new(sharp: u64) -> Self {
            Self {
                movement: Movement::default(),
                sharp: Duration::from_millis(sharp),
                drawing: Duration::from_millis(16),
            }
        }

        /// Draws frames for `time` ms, during which the camera moves or not. Returns the resolution
        /// of each.
        fn draw(&mut self, time: u64, moves: bool, by_hand: bool) -> Vec<u32> {
            let mut left = Duration::from_millis(time);
            let mut drawn = Vec::new();
            while !left.is_zero() {
                let step = if moves { Vec3::X } else { Vec3::ZERO };
                let resolution = self.movement.frame(Frame {
                    camera: Transform::from_translation(self.movement.last.translation + step),
                    by_hand,
                    took: self.drawing,
                    waited: false,
                });
                left = left.saturating_sub(self.drawing);
                let shortest = Duration::from_millis(16);
                self.drawing = (self.sharp / resolution.0.pow(2)).max(shortest);
                drawn.push(resolution.0);
            }
            drawn
        }

        fn drag(&mut self, time: u64) -> Vec<u32> {
            self.draw(time, true, true)
        }

        fn rest(&mut self, time: u64) -> Vec<u32> {
            self.draw(time, false, false)
        }
    }

    #[test]
    fn a_fast_computer_always_draws_sharp() {
        let mut computer = Computer::new(5);
        for _ in 0..3 {
            assert!(computer.drag(1000).iter().all(|drawn| *drawn == 1));
            assert!(computer.rest(1000).iter().all(|drawn| *drawn == 1));
        }
    }

    /// Frames take longer while a model is opened, but this says nothing about the next movement.
    #[test]
    fn a_few_long_frames_at_rest_make_no_difference() {
        let mut computer = Computer::new(5);
        computer.drag(500);
        computer.rest(500);
        for _ in 0..3 {
            computer.drawing = Duration::from_millis(250);
            computer.rest(100);
        }
        computer.rest(200);
        assert!(computer.drag(500).iter().all(|drawn| *drawn == 1));
    }

    #[test]
    fn a_slow_computer_starts_a_movement_with_fewer_pixels() {
        let mut computer = Computer::new(190);
        // Nothing is known before the first movement.
        let first = computer.drag(2000);
        assert_eq!((first[0], first[first.len() - 1]), (1, 3));
        let rest = computer.rest(1000);
        assert_eq!((rest[0], rest[rest.len() - 1]), (3, 1));
        assert!(computer.drag(1000).iter().all(|drawn| *drawn == 3));

        // Once the camera is further away, a movement only starts with the pixels it needs.
        computer.sharp = Duration::from_millis(40);
        computer.rest(1000);
        assert!(computer.drag(1000).iter().all(|drawn| *drawn == 2));
        computer.sharp = Duration::from_millis(10);
        computer.rest(1000);
        assert!(computer.drag(1000).iter().all(|drawn| *drawn == 1));
    }

    #[test]
    fn a_pause_with_the_button_held_does_not_make_the_view_sharp() {
        let mut computer = Computer::new(190);
        computer.drag(2000);
        assert!(
            computer
                .draw(1000, false, true)
                .iter()
                .all(|drawn| *drawn == 3)
        );
        // Neither does the time between the notches of the wheel.
        assert!(computer.rest(150).iter().all(|drawn| *drawn == 3));
        assert!(computer.drag(100).iter().all(|drawn| *drawn == 3));
    }

    #[test]
    fn a_single_jump_is_sharp() {
        let mut computer = Computer::new(190);
        computer.drag(2000);
        computer.rest(1000);
        // An agent moves the camera in one go, and may take a picture right after.
        assert_eq!(computer.draw(1, true, false), [1]);
        assert!(computer.rest(1000).iter().all(|drawn| *drawn == 1));
        // A turn to one of the sides takes many frames.
        assert_eq!(computer.draw(500, true, false)[..3], [1, 3, 3]);
    }

    /// The time that the app waits between frames says nothing about how long they take.
    #[test]
    fn waiting_does_not_count_as_slow() {
        let mut computer = Computer::new(5);
        computer.drag(500);
        computer.rest(500);
        for _ in 0..100 {
            let camera = computer.movement.last;
            computer.movement.frame(Frame {
                camera,
                by_hand: false,
                took: Duration::from_millis(100),
                waited: true,
            });
        }
        assert!(computer.drag(500).iter().all(|drawn| *drawn == 1));
    }
}
