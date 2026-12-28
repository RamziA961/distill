//! Decides how large the pixels of the 3D view are in each frame: as small as the computer can draw
//! them without the movement of the camera becoming slow, and always the smallest at rest.

use std::{collections::VecDeque, time::Duration};

use bevy::prelude::*;

use super::PixelSize;

/// A frame that takes longer than this is slow, on most displays. At 60 frames per second, each
/// takes 17 ms.
const SLOW_FRAME: Duration = Duration::from_millis(22);

/// A frame that takes longer than this is slow on any display. At 30 frames per second, each takes
/// 33 ms.
const SLOWEST_DISPLAY: Duration = Duration::from_millis(42);

/// How much time slow frames may take during a movement before the pixels are made larger. This is
/// three frames that are just too slow, or a single one that is much too slow.
const PATIENCE: Duration = Duration::from_millis(66);

/// How many frames after a change of the pixels' size still show how long the frames before it took.
/// The GPU works a little behind the app.
const DELAY: u32 = 2;

/// From how many sharp frames to tell how long one takes. A few that took long for another reason,
/// such as a model that was being opened, then make no difference.
const REMEMBERED: usize = 9;

/// How long the camera has to be still before it counts as resting. It is long enough that the
/// view stays the same between the notches of a mouse wheel.
const REST: Duration = Duration::from_millis(200);

/// What there is to know about a frame before it is drawn.
#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub(super) camera: Transform,
    /// Whether the user holds a mouse button or turns the wheel.
    pub(super) by_hand: bool,
    /// The time since the frame before.
    pub(super) took: Duration,
    /// Whether the app waited during that time because nothing changed. The time then does not say
    /// how long drawing took.
    pub(super) waited: bool,
}

/// How the camera moves, and how long frames take.
///
/// While the camera rests, the view is drawn sharp, which shows how long that takes. The next
/// movement can then start with pixels of the right size. If its frames are slow all the same, the
/// pixels are made larger.
#[derive(Default)]
pub(super) struct Movement {
    /// Where the camera was in the last frame.
    last: Transform,
    /// The time since the camera last changed its place, or `None` if it is resting.
    still: Option<Duration>,
    /// The size of the pixels during this movement, or `None` if there is none.
    moving: Option<PixelSize>,
    /// The size of the pixels at the end of the last movement.
    before: PixelSize,
    /// How much time slow frames have taken with pixels of this size.
    slow: Duration,
    /// How long the last sharp frames took since the camera came to rest, up to [`REMEMBERED`].
    sharp: VecDeque<Duration>,
    /// How long the shortest frame took.
    shortest: Option<Duration>,
    /// The number of coming frames whose time does not count yet.
    unsure: u32,
}

impl Movement {
    /// The size of the pixels with which to draw `frame`.
    pub(super) fn frame(&mut self, frame: Frame) -> PixelSize {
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
        self.shortest = Some(self.shortest.map_or(took, |shortest| shortest.min(took)));
        let Some(pixels) = self.moving else {
            self.sharp.truncate(REMEMBERED - 1);
            self.sharp.push_front(took);
            return;
        };
        if took > self.longest() {
            self.slow += took;
        }
        if self.slow >= PATIENCE {
            self.change_to(Some(pixels.softer()));
        }
    }

    /// How long a frame can take before it is slow.
    ///
    /// Some displays only show 30 frames per second, for example to save power. Frames then never
    /// take less time, however few pixels are drawn.
    fn longest(&self) -> Duration {
        let shortest = self.shortest.unwrap_or_default();
        (shortest * 5 / 4).clamp(SLOW_FRAME, SLOWEST_DISPLAY)
    }

    fn start(&mut self) {
        let mut sharp = Vec::from_iter(self.sharp.iter().copied());
        sharp.sort();
        // If the camera did not rest for long enough to know, go on as before.
        let pixels =
            (sharp.get(sharp.len() / 2)).map_or(self.before, |sharp| self.suited_to(*sharp));
        self.change_to(Some(pixels));
    }

    /// The smallest pixels with which frames should not be slow, if a sharp one takes `sharp`.
    fn suited_to(&self, sharp: Duration) -> PixelSize {
        let mut pixels = PixelSize::SHARP;
        while sharp / pixels.0.pow(2) > self.longest() && pixels != PixelSize::SOFTEST {
            pixels = pixels.softer();
        }
        pixels
    }

    fn rest(&mut self) {
        self.still = None;
        if let Some(pixels) = self.moving {
            self.before = pixels;
            self.sharp.clear();
            self.change_to(None);
        }
    }

    fn change_to(&mut self, moving: Option<PixelSize>) {
        if moving.unwrap_or_default() != self.moving.unwrap_or_default() {
            self.unsure = DELAY;
        }
        self.moving = moving;
        self.slow = Duration::ZERO;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A computer that needs `sharp` to draw a sharp view, and less if the pixels are larger.
    struct Computer {
        movement: Movement,
        sharp: Duration,
        /// The time between two frames that the display shows.
        display: Duration,
        /// How long the frame that was drawn last takes.
        drawing: Duration,
    }

    impl Computer {
        fn new(sharp: u64) -> Self {
            Self::with_display(sharp, 16)
        }

        fn with_display(sharp: u64, display: u64) -> Self {
            Self {
                movement: Movement::default(),
                sharp: Duration::from_millis(sharp),
                display: Duration::from_millis(display),
                drawing: Duration::from_millis(display),
            }
        }

        /// Draws frames for `time` ms, during which the camera moves or not. Returns the size of
        /// the pixels in each.
        fn draw(&mut self, time: u64, moves: bool, by_hand: bool) -> Vec<u32> {
            let mut left = Duration::from_millis(time);
            let mut drawn = Vec::new();
            while !left.is_zero() {
                let step = if moves { Vec3::X } else { Vec3::ZERO };
                let pixels = self.movement.frame(Frame {
                    camera: Transform::from_translation(self.movement.last.translation + step),
                    by_hand,
                    took: self.drawing,
                    waited: false,
                });
                left = left.saturating_sub(self.drawing);
                self.drawing = (self.sharp / pixels.0.pow(2)).max(self.display);
                drawn.push(pixels.0);
            }
            drawn
        }

        fn drag(&mut self, time: u64) -> Vec<u32> {
            self.draw(time, true, true)
        }

        fn pause(&mut self, time: u64) -> Vec<u32> {
            self.draw(time, false, true)
        }

        fn rest(&mut self, time: u64) -> Vec<u32> {
            self.draw(time, false, false)
        }
    }

    /// Checks that all frames in `drawn` have pixels of `size`.
    #[track_caller]
    fn assert_all(drawn: Vec<u32>, size: u32) {
        assert!(drawn.iter().all(|pixels| *pixels == size), "{drawn:?}");
    }

    #[test]
    fn a_fast_computer_always_draws_sharp() {
        let mut computer = Computer::new(5);
        for _ in 0..3 {
            assert_all(computer.drag(1000), 1);
            assert_all(computer.rest(1000), 1);
        }
    }

    /// With larger pixels, the frames would take just as long.
    #[test]
    fn a_display_with_few_frames_does_not_make_the_view_soft() {
        let mut computer = Computer::with_display(5, 33);
        for _ in 0..3 {
            assert_all(computer.drag(1000), 1);
            assert_all(computer.rest(1000), 1);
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
        assert_all(computer.drag(500), 1);
    }

    #[test]
    fn a_slow_computer_starts_a_movement_with_larger_pixels() {
        let mut computer = Computer::new(190);
        // Nothing is known before the first movement.
        let first = computer.drag(2000);
        assert_eq!((first[0], first[first.len() - 1]), (1, 3));
        let rest = computer.rest(1000);
        assert_eq!((rest[0], rest[rest.len() - 1]), (3, 1));
        assert_all(computer.drag(1000), 3);

        // Once the camera is further away, the pixels are only as large as they need to be.
        for (sharp, size) in [(40, 2), (10, 1)] {
            computer.sharp = Duration::from_millis(sharp);
            computer.rest(1000);
            assert_all(computer.drag(1000), size);
        }
    }

    #[test]
    fn a_pause_in_a_movement_does_not_make_the_view_sharp() {
        let mut computer = Computer::new(190);
        computer.drag(2000);
        assert_all(computer.pause(1000), 3);
        // The time between the notches of the wheel does not either.
        assert_all(computer.rest(150), 3);
        assert_all(computer.drag(100), 3);
    }

    #[test]
    fn a_single_jump_is_sharp() {
        let mut computer = Computer::new(190);
        computer.drag(2000);
        computer.rest(1000);
        // An agent moves the camera in one go, and may take a picture right after.
        assert_eq!(computer.draw(1, true, false), [1]);
        assert_all(computer.rest(1000), 1);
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
            computer.movement.frame(Frame {
                camera: computer.movement.last,
                by_hand: false,
                took: Duration::from_millis(100),
                waited: true,
            });
        }
        assert_all(computer.drag(500), 1);
    }
}
