//! Looking at the app: the camera and screenshots.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Moves the orbit camera by whichever fields are given. With none, it only answers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraParams {
    /// The point the camera looks at and turns around, in world units.
    #[serde(default)]
    pub target: Option<[f32; 3]>,
    /// How far the camera is from its target, in world units.
    #[serde(default)]
    pub distance: Option<f32>,
    /// The turn around the vertical axis, in radians.
    #[serde(default)]
    pub yaw: Option<f32>,
    /// The tilt up or down, in radians; negative looks down.
    #[serde(default)]
    pub pitch: Option<f32>,
}

/// Where the orbit camera is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraState {
    pub target: [f32; 3],
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScreenshotParams {
    /// Where to write the PNG. By default `window.png` in a new folder in `temp/`.
    #[serde(default)]
    pub path: Option<PathBuf>,
}

/// Where the screenshot is written. The file appears a frame or two later, whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Screenshot {
    pub path: PathBuf,
}
