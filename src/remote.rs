//! The control server, through which other programs on this computer can use the app, such as an
//! agent that builds a model.
//!
//! Every window has one, on a [`socket`] of its own, unless `DISTILL_NO_AGENTS` is set. A method is
//! what a client can ask for. Their names, parameters and results are defined in
//! `distill_protocol`, which clients also use. To call one from the shell, use `scripts/call`.
//!
//! - `command` carries out a [`Command`]. `action` triggers a keymap action, as its key or button
//!   would.
//! - `start` has another method called when its turn comes, and `work` says how far that has got.
//!   `cancel` cancels it. See [`work`].
//! - `status`, `measure` and `library` answer questions about the open object, its field, and the
//!   modules that scripts can import.
//! - `render` and `screenshot` write a PNG, either of the model alone or of the whole window. The
//!   file appears one or more frames after the answer. It is always complete, because it is first
//!   written under another name and then renamed.
//! - `view` and `camera` set how the model is shown, and answer with the current settings.
//!
//! Bevy's remote protocol runs the methods. It has methods of its own, which could change anything
//! in the app, so clients cannot call those.

use std::path::{Path, PathBuf};

use bevy::{
    prelude::*,
    render::view::screenshot::{Screenshot as Capture, ScreenshotCaptured},
};
use bevy_remote::{BrpError, BrpResult, RemotePlugin, error_codes};
use distill_local::{connection::Windows, settings::SettingsFile};
use distill_protocol::{
    CANCELLED, COMMAND_FAILED, CameraParams, CameraState, Command, NOT_READY, Paths, REFUSED,
    Request, Screenshot, ScreenshotParams, method,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    action::Action,
    command,
    error::{ErrorKind, UserError},
    object::Actor,
    output::new_output_dir,
    view::camera::{MainCamera, orbit::OrbitCamera},
};

mod capture;
mod library;
pub use library::library;
mod measure;
mod render;
mod socket;
mod status;
mod view;
mod work;

use capture::{CapturePlugin, Countdown, Picture, Shaders};

/// The start of the names of the methods that clients can call. Bevy's own methods can change
/// anything in the app and do not start with this.
const METHODS: &str = "distill/";

/// Starts the control server, with its methods and its socket.
pub struct DistillRemotePlugin {
    /// Where clients can find the window. Without this, none can connect.
    pub windows: Option<Windows>,
    /// The settings, which say whether clients can use the app.
    pub settings: Option<SettingsFile>,
}

impl DistillRemotePlugin {
    /// The control server for the programs of the user who runs the app.
    pub fn for_user() -> Self {
        Self {
            windows: Windows::users(),
            settings: SettingsFile::users(),
        }
    }
}

impl Plugin for DistillRemotePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            RemotePlugin::default()
                .with_method_main(method::SCREENSHOT, screenshot)
                .with_method_main(method::COMMAND, command)
                .with_method_main(method::START, work::start)
                .with_method_main(method::WORK, work::progress)
                .with_method_main(method::CANCEL, work::cancel)
                .with_method_main(method::ACTION, action)
                .with_method_main(method::CAMERA, camera)
                .with_method_main(method::RENDER, render::render)
                .with_method_main(method::VIEW, view::view)
                .with_method_main(method::MEASURE, measure::measure)
                .with_method_main(
                    method::LIBRARY,
                    |In(_): In<Option<Value>>| answer(library()),
                )
                .with_method_main(method::STATUS, status::status),
            socket::SocketPlugin {
                windows: self.windows.clone(),
                settings: self.settings.clone(),
            },
            CapturePlugin,
            work::WorkPlugin,
        ))
        .add_systems(
            Update,
            (
                render::layer_subjects,
                render::capture_renders,
                capture_window,
            ),
        );
    }
}

/// Reads the parameters of `request`, which is a whole [`Request`], as a `T`. If there are none,
/// they are read as `{}`. Relative paths in them are resolved from the client's folder.
fn parse<T: Paths + for<'de> Deserialize<'de>>(request: Option<Value>) -> BrpResult<T> {
    let request = request.unwrap_or_default();
    let Request { params, folder, .. } =
        serde_json::from_value(request).map_err(|error| invalid(error.to_string()))?;
    let mut params: T = serde_json::from_value(params.unwrap_or_else(|| json!({})))
        .map_err(|error| invalid(error.to_string()))?;
    params.start_at(folder.as_deref()).map_err(|path| {
        invalid(format!(
            "It is not known where {} is, because the request has no folder: give the whole path.",
            path.display()
        ))
    })?;
    Ok(params)
}

fn invalid(message: String) -> BrpError {
    BrpError {
        code: error_codes::INVALID_PARAMS,
        message,
        data: None,
    }
}

/// The error for a request that the app cannot carry out in its current state.
fn refused(message: &str) -> BrpError {
    BrpError {
        code: REFUSED,
        message: message.to_string(),
        data: None,
    }
}

/// The error for a command that failed.
fn failed(error: &UserError) -> BrpError {
    BrpError {
        code: match error.kind() {
            ErrorKind::Failed => COMMAND_FAILED,
            ErrorKind::NotReady => NOT_READY,
            ErrorKind::Cancelled => CANCELLED,
        },
        message: error.to_string(),
        data: None,
    }
}

fn answer(result: impl Serialize) -> BrpResult {
    serde_json::to_value(result).map_err(BrpError::internal)
}

fn screenshot(In(params): In<Option<Value>>, mut commands: Commands) -> BrpResult {
    let ScreenshotParams { path } = parse(params)?;
    let path = match path {
        Some(path) => path,
        None => new_output_dir("screenshot")
            .map_err(BrpError::internal)?
            .join("window.png"),
    };
    commands.spawn((
        Picture(path.clone()),
        PendingScreenshot(Countdown::default()),
    ));
    answer(Screenshot { path })
}

/// A picture of the window that was asked for.
#[derive(Component)]
struct PendingScreenshot(Countdown);

/// Takes the pictures of the window that can be taken now, one in each frame. Bevy only captures a
/// window once per frame, and drops the others.
fn capture_window(
    mut commands: Commands,
    mut pending: Query<(Entity, &Picture, &mut PendingScreenshot)>,
    shaders: Res<Shaders>,
) {
    for (entity, picture, mut screenshot) in &mut pending {
        if !screenshot.0.is_over(&shaders) {
            continue;
        }
        let picture = picture.clone();
        let path = picture.0.clone();
        commands.entity(entity).despawn();
        // Bevy removes the capture once it was observed.
        commands
            .spawn((Capture::primary_window(), picture))
            .observe(move |captured: On<ScreenshotCaptured>| {
                if let Err(error) = save_png(&captured.image, &path) {
                    error!("Cannot write the screenshot {}: {error}", path.display());
                }
            });
        return;
    }
}

/// Writes `image` as an RGB PNG to `path`. It is first written to a file next to it, so that
/// nobody ever sees an incomplete image.
fn save_png(image: &Image, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let rgb = image.clone().try_into_dynamic()?.into_rgb8();
    let part = path.with_extension("png.part");
    rgb.save_with_format(&part, image::ImageFormat::Png)?;
    std::fs::rename(&part, path)?;
    Ok(())
}

fn command(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let command: Command = parse(params)?;
    let outcome = command::run_by(world, command, Actor::Agent).map_err(|error| failed(&error))?;
    answer(outcome)
}

#[derive(Deserialize)]
struct ActionParams {
    action: Action,
}

impl Paths for ActionParams {
    fn paths(&mut self) -> Vec<&mut PathBuf> {
        let Self { action: _ } = self;
        Vec::new()
    }
}

fn action(In(params): In<Option<Value>>, mut actions: MessageWriter<Action>) -> BrpResult {
    let ActionParams { action } = parse(params)?;
    // It would count as the user's, who can replace any file.
    if matches!(action, Action::Save) {
        return Err(refused(
            "The action Save is only for the user. Use the command `save` instead.",
        ));
    }
    actions.write(action);
    Ok(Value::Null)
}

fn camera(
    In(params): In<Option<Value>>,
    mut orbit: Single<&mut OrbitCamera, With<MainCamera>>,
) -> BrpResult {
    let CameraParams {
        target,
        distance,
        yaw,
        pitch,
    } = parse(params)?;
    if let Some(target) = target {
        orbit.target = Vec3::from(target);
    }
    if let Some(distance) = distance {
        orbit.distance = distance;
    }
    if let Some(yaw) = yaw {
        orbit.yaw = yaw;
    }
    if let Some(pitch) = pitch {
        orbit.pitch = pitch;
    }
    answer(CameraState {
        target: orbit.target.to_array(),
        distance: orbit.distance,
        yaw: orbit.yaw,
        pitch: orbit.pitch,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// Both become ready in the same frame, but Bevy would drop the second.
    #[test]
    fn two_screenshots_are_taken_one_after_the_other() {
        let mut app = App::new();
        let (_sender, receiver) = mpsc::channel();
        app.insert_resource(Shaders::new(receiver))
            .add_systems(Update, capture_window);
        for name in ["a.png", "b.png"] {
            app.world_mut().spawn((
                Picture(name.into()),
                PendingScreenshot(Countdown::default()),
            ));
        }
        let mut taken = 0;
        for _ in 0..10 {
            app.update();
            let world = app.world_mut();
            let now = world.query::<&Capture>().iter(world).count();
            assert!(now <= taken + 1, "{} in one frame", now - taken);
            taken = now;
        }
        assert_eq!(taken, 2);
    }
}
