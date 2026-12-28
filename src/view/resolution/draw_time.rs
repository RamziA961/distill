//! Measures how long the GPU takes to draw the 3D view.
//!
//! The time between two frames would not tell. It also depends on the display, and on how long the
//! app waits because nothing changes. The GPU therefore says itself when it has finished a frame.

use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use bevy::{
    platform::time::Instant,
    prelude::*,
    render::{Render, RenderApp, RenderSystems, renderer::RenderQueue},
};

use super::Stretch;

/// From how many frames to tell how long drawing takes. If only one or two of them took long, there
/// was another reason, such as a step that ran on the GPU at the same time.
const FRAMES: usize = 3;

/// How long the last frames took to draw. The main world and the render world have the same one.
#[derive(Resource, Clone, Default)]
pub(super) struct DrawTimes(Arc<Mutex<Times>>);

impl DrawTimes {
    /// How long the GPU would take to draw a sharp view, or `None` if this is not known yet.
    pub(super) fn sharp(&self) -> Option<Duration> {
        self.lock().sharp.into_iter().min().flatten()
    }

    fn lock(&self) -> MutexGuard<'_, Times> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[derive(Default)]
struct Times {
    /// How long each of the last frames would have taken if it were sharp. It is `None` for frames
    /// that have not been drawn yet, which is less than any time.
    sharp: [Option<Duration>; FRAMES],
    /// When the GPU finished the last frame.
    finished: Option<Instant>,
    /// How many frames the GPU still has to finish.
    waiting: u32,
}

impl Times {
    /// Notes that the GPU was given a frame at `given` and finished it at `now`. `share` is the
    /// share of the view's pixels that were drawn.
    fn finish(&mut self, given: Instant, now: Instant, share: f32) {
        // The GPU only started on it after the frame before.
        let started = self.finished.map_or(given, |finished| finished.max(given));
        self.sharp.rotate_right(1);
        self.sharp[0] = Some((now - started).div_f32(share));
        self.finished = Some(now);
        self.waiting -= 1;
    }
}

/// Adds [`DrawTimes`] to `app`, and measures each frame.
pub(super) fn plugin(app: &mut App) {
    let times = DrawTimes::default();
    app.insert_resource(times.clone());
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .insert_resource(times)
        .add_systems(Render, measure.after(RenderSystems::Render));
    #[cfg(not(target_family = "wasm"))]
    render_app
        .add_systems(bevy::render::RenderStartup, listener::start)
        .add_systems(Render, listener::listen.after(measure));
}

fn measure(view: Single<&Stretch>, queue: Res<RenderQueue>, times: Res<DrawTimes>) {
    let share = view.drawn.element_product() / view.size.element_product();
    let given = Instant::now();
    times.lock().waiting += 1;
    let times = times.clone();
    queue.on_submitted_work_done(move || times.lock().finish(given, Instant::now(), share));
}

/// Asks the GPU whether it has finished a frame. A browser tells this without being asked.
#[cfg(not(target_family = "wasm"))]
mod listener {
    use std::sync::mpsc::{self, Sender};

    use bevy::render::{render_resource::PollType, renderer::RenderDevice};

    use super::*;

    /// How long to wait before asking again.
    const PAUSE: Duration = Duration::from_millis(1);

    /// Tells the listener that the GPU was given a frame.
    #[derive(Resource)]
    pub(super) struct Listener(Sender<()>);

    /// Listens on a thread of its own, which ends with the app.
    pub(super) fn start(mut commands: Commands, device: Res<RenderDevice>, times: Res<DrawTimes>) {
        let (given, frames) = mpsc::channel();
        let (device, times) = (device.wgpu_device().clone(), times.clone());
        std::thread::spawn(move || {
            for () in frames {
                // Letting wgpu wait would be simpler, but no frame could be shown meanwhile.
                while times.lock().waiting > 0 && device.poll(PollType::Poll).is_ok() {
                    std::thread::sleep(PAUSE);
                }
            }
        });
        commands.insert_resource(Listener(given));
    }

    pub(super) fn listen(listener: Res<Listener>) {
        // This only fails if the thread has ended, and then nothing is measured.
        _ = listener.0.send(());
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
        let times = DrawTimes::default();
        for (given, finished) in frames {
            let mut times = times.lock();
            times.waiting += 1;
            times.finish(start + *given * MS, start + *finished * MS, share);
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
