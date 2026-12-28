//! Hears from the GPU as soon as it has finished a frame. On a desktop, it only says so when it is
//! asked.

use std::{
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::Duration,
};

use bevy::{
    prelude::*,
    render::{
        Render, RenderApp, RenderStartup, RenderSystems,
        render_resource::PollType,
        renderer::{RenderDevice, RenderQueue},
    },
};

/// How long to wait before asking again.
const PAUSE: Duration = Duration::from_millis(1);

/// Asks the GPU on a thread of its own, for as long as a frame is being drawn.
pub(super) struct ListenerPlugin;

impl Plugin for ListenerPlugin {
    fn build(&self, app: &mut App) {
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .add_systems(RenderStartup, start)
                .add_systems(Render, listen.after(RenderSystems::Render));
        }
    }
}

/// Takes a receiver for each frame, whose sender is dropped once the GPU has finished the frame.
#[derive(Resource)]
struct Frames(Sender<Receiver<()>>);

fn start(mut commands: Commands, device: Res<RenderDevice>) {
    let (sender, frames) = mpsc::channel::<Receiver<()>>();
    let device = device.wgpu_device().clone();
    thread::spawn(move || {
        for finished in frames {
            // Letting wgpu wait would be simpler, but no frame could be shown meanwhile.
            while finished.recv_timeout(PAUSE) == Err(RecvTimeoutError::Timeout) {
                // If the GPU was lost, the app ends.
                _ = device.poll(PollType::Poll);
            }
        }
    });
    commands.insert_resource(Frames(sender));
}

fn listen(queue: Res<RenderQueue>, frames: Res<Frames>) {
    let (sender, finished) = mpsc::channel();
    queue.on_submitted_work_done(move || drop(sender));
    // The thread runs for as long as the app does.
    _ = frames.0.send(finished);
}
