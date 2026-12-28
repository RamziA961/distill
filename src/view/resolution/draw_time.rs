//! Measures how long the GPU takes to draw the 3D view.
//!
//! The time between two frames would not tell. It also depends on the display, and on how long the
//! app waits because nothing changes. The GPU therefore says itself when it has finished a frame.

use std::{
    sync::{Mutex, mpsc},
    time::Duration,
};

use bevy::{
    platform::time::Instant,
    prelude::*,
    render::{Render, RenderApp, RenderSystems, renderer::RenderQueue},
};

use super::Stretch;

#[cfg(not(target_family = "wasm"))]
mod listener;

/// From how many frames to tell how long drawing takes. If only one or two of them took long, there
/// was another reason, such as a step that ran on the GPU at the same time.
const FRAMES: usize = 3;

/// Measures each frame, and adds [`DrawTimes`].
pub(super) struct DrawTimesPlugin;

impl Plugin for DrawTimesPlugin {
    fn build(&self, app: &mut App) {
        let (sender, receiver) = mpsc::channel();
        app.insert_resource(DrawTimes {
            drawn: Mutex::new(receiver),
            times: Times::default(),
        });
        // A browser says by itself when the GPU has finished a frame.
        #[cfg(not(target_family = "wasm"))]
        app.add_plugins(listener::ListenerPlugin);
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .insert_resource(DrawnSender(sender))
                .add_systems(Render, measure.after(RenderSystems::Render));
        }
    }
}

/// How long the last frames took to draw.
#[derive(Resource)]
pub(super) struct DrawTimes {
    /// The frames that the GPU has finished, waiting to be taken into account.
    drawn: Mutex<mpsc::Receiver<Drawn>>,
    times: Times,
}

impl DrawTimes {
    /// How long the GPU would take to draw a sharp view, or `None` if this is not known yet. Call
    /// this in every frame, so that the finished frames do not pile up.
    pub(super) fn sharp(&mut self) -> Option<Duration> {
        let drawn = self.drawn.get_mut().unwrap_or_else(|e| e.into_inner());
        for frame in drawn.try_iter() {
            self.times.add(frame);
        }
        self.times.sharp()
    }
}

/// A frame that the GPU has finished.
struct Drawn {
    /// When the GPU was given the frame.
    given: Instant,
    finished: Instant,
    /// The share of the view's pixels that were drawn.
    share: f32,
}

#[derive(Resource)]
struct DrawnSender(mpsc::Sender<Drawn>);

fn measure(view: Single<&Stretch>, queue: Res<RenderQueue>, sender: Res<DrawnSender>) {
    let share = view.drawn.element_product() / view.size.element_product();
    let given = Instant::now();
    let sender = sender.0.clone();
    queue.on_submitted_work_done(move || {
        // The receiver exists for as long as the app does.
        _ = sender.send(Drawn {
            given,
            finished: Instant::now(),
            share,
        });
    });
}

#[derive(Default)]
struct Times {
    /// How long each of the last frames would have taken if it were sharp. It is `None` for frames
    /// that have not been drawn yet, which is less than any time.
    sharp: [Option<Duration>; FRAMES],
    /// When the GPU finished the last frame.
    finished: Option<Instant>,
}

impl Times {
    fn add(&mut self, frame: Drawn) {
        // The GPU only started on it after the frame before.
        let started = (self.finished).map_or(frame.given, |finished| finished.max(frame.given));
        self.sharp.rotate_right(1);
        self.sharp[0] = Some((frame.finished - started).div_f32(frame.share));
        self.finished = Some(frame.finished);
    }

    fn sharp(&self) -> Option<Duration> {
        self.sharp.into_iter().min().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// The time for a sharp view, after frames that were given to the GPU and finished at these
    /// times, in ms. All of them drew this share of the pixels.
    fn sharp(share: f32, frames: &[(u32, u32)]) -> Option<Duration> {
        let start = Instant::now();
        let mut times = Times::default();
        for (given, finished) in frames {
            times.add(Drawn {
                given: start + *given * MS,
                finished: start + *finished * MS,
                share,
            });
        }
        times.sharp()
    }

    #[test]
    fn a_frame_only_counts_from_when_the_one_before_was_finished() {
        assert_eq!(sharp(1.0, &[(0, 30), (10, 60), (20, 90)]), Some(30 * MS));
        // A display with few frames, or an app that waits, makes no difference.
        assert_eq!(sharp(1.0, &[(0, 5), (100, 105), (200, 205)]), Some(5 * MS));
    }

    #[test]
    fn a_soft_view_tells_how_long_a_sharp_one_takes() {
        assert_eq!(sharp(0.25, &[(0, 10), (20, 30), (40, 50)]), Some(40 * MS));
    }

    #[test]
    fn it_takes_a_few_frames_to_tell() {
        assert_eq!(sharp(1.0, &[(0, 5), (20, 25)]), None);
        // The GPU was busy with something else.
        assert_eq!(sharp(1.0, &[(0, 5), (20, 120), (120, 220)]), Some(5 * MS));
    }
}
