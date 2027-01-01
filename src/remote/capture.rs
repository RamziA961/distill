//! Waits before a picture is taken, until everything in it can be drawn. Whatever still needs a
//! shader that is being compiled is left out of a frame. For example, each view of the model has a
//! shader of its own, which is only compiled once the view is first shown.

use std::{
    path::PathBuf,
    sync::{Mutex, mpsc},
};

use bevy::{
    prelude::*,
    render::{Render, RenderApp, RenderSystems, render_resource::PipelineCache},
};

/// How many frames in a row must have had all their shaders before a picture is taken. What has
/// changed in the app is only drawn a frame later, and the app hears about that frame's shaders
/// another frame later. A new image also only reaches the GPU a frame after it was created, and a
/// capture that is asked for before that is dropped.
const COMPLETE_FRAMES: u8 = 3;

/// A picture that was asked for, which goes to this path. Whatever works on it has this until the
/// picture is written, or could not be.
#[derive(Component, Clone)]
pub(super) struct Picture(pub(super) PathBuf);

/// Adds [`Shaders`].
pub(super) struct CapturePlugin;

impl Plugin for CapturePlugin {
    fn build(&self, app: &mut App) {
        let (sender, receiver) = mpsc::channel();
        app.insert_resource(Shaders::new(receiver))
            .add_systems(PreUpdate, hear_about_shaders);
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .insert_resource(ShadersSender(sender))
                .add_systems(Render, watch_shaders.after(RenderSystems::Render));
        }
    }
}

/// Whether the last frame had all its shaders.
#[derive(Resource)]
pub(super) struct Shaders {
    frames: Mutex<mpsc::Receiver<bool>>,
    are_ready: bool,
}

impl Shaders {
    /// Takes a receiver that gets whether each frame had all its shaders.
    pub(super) fn new(frames: mpsc::Receiver<bool>) -> Self {
        Self {
            frames: Mutex::new(frames),
            are_ready: true,
        }
    }
}

#[derive(Resource)]
struct ShadersSender(mpsc::Sender<bool>);

fn watch_shaders(pipelines: Res<PipelineCache>, sender: Res<ShadersSender>) {
    // The receiver exists for as long as the app does.
    _ = sender
        .0
        .send(pipelines.waiting_pipelines().next().is_none());
}

fn hear_about_shaders(mut shaders: ResMut<Shaders>) {
    let shaders = &mut *shaders;
    let frames = shaders.frames.get_mut().unwrap_or_else(|e| e.into_inner());
    if let Some(are_ready) = frames.try_iter().last() {
        shaders.are_ready = are_ready;
    }
}

/// Counts the frames before a picture is taken.
#[derive(Default)]
pub(super) struct Countdown {
    complete: u8,
}

impl Countdown {
    /// Counts a frame, and returns whether the picture can be taken now.
    pub(super) fn is_over(&mut self, shaders: &Shaders) -> bool {
        if !shaders.are_ready {
            self.complete = 0;
        } else if self.complete == COMPLETE_FRAMES {
            return true;
        } else {
            self.complete += 1;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_waits_for_shaders() {
        let mut app = App::new();
        let (sender, receiver) = mpsc::channel();
        app.insert_resource(Shaders::new(receiver))
            .add_systems(PreUpdate, hear_about_shaders);
        let mut countdown = Countdown::default();
        // A shader is missing in the second frame, and is there again in the fifth.
        let taken = [true, false, false, false, true, true, true, true].map(|are_ready| {
            sender.send(are_ready).unwrap();
            app.update();
            countdown.is_over(app.world().resource::<Shaders>())
        });
        assert_eq!(
            taken,
            [false, false, false, false, false, false, false, true]
        );
    }
}
