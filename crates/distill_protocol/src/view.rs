//! Ways to look at the app: the camera, renders, screenshots, and how the preview is drawn.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Region;

/// Moves the orbit camera. Only the fields that are given change. With none, it only answers
/// with where the camera is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraParams {
    /// The point that the camera looks at and turns around, in world units.
    #[serde(default)]
    pub target: Option<[f32; 3]>,
    /// The distance from the camera to its target, in world units.
    #[serde(default)]
    pub distance: Option<f32>,
    /// The camera's turn around the vertical axis, in radians.
    #[serde(default)]
    pub yaw: Option<f32>,
    /// The camera's tilt up or down, in radians. Negative values look down.
    #[serde(default)]
    pub pitch: Option<f32>,
}

/// Where the orbit camera is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraState {
    /// The point that the camera looks at and turns around.
    pub target: [f32; 3],
    /// How far the camera is from it.
    pub distance: f32,
    /// The camera's turn to the side, in radians.
    pub yaw: f32,
    /// The camera's tilt up or down, in radians. Negative values look down.
    pub pitch: f32,
}

/// Takes a picture of the whole window, as the user sees it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScreenshotParams {
    /// Where to write the PNG. By default, `window.png` in a new folder in `temp/`.
    #[serde(default)]
    pub path: Option<PathBuf>,
}

/// The file that the screenshot is written to. It appears a frame or two later, and is always
/// complete once it does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Screenshot {
    #[serde(serialize_with = "crate::paths::as_text::one")]
    #[schemars(with = "PathBuf")]
    pub path: PathBuf,
}

/// Renders only `subject` to a PNG, without the editor, the gizmos or the other model. It uses a
/// separate camera, framed on the subject and turned like the app's camera unless told
/// otherwise. The preview's current mode and section are used. The app's own camera and window
/// do not change.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderParams {
    /// Where to write the PNG. By default, `render.png` in a new folder in `temp/`.
    #[serde(default)]
    pub path: Option<PathBuf>,
    /// What to frame. By default, the result.
    #[serde(default)]
    pub subject: Subject,
    /// Frames only the part of the subject inside this box, in model units, for a close look.
    /// `{"min": [null, 0.5, null]}` is everything above y = 0.5. The rest of the subject is
    /// still drawn, so anything in front still hides what is behind it. By default, the whole
    /// subject is framed.
    #[serde(default)]
    pub region: Option<Region>,
    /// The camera's turn around the vertical axis, in radians. By default, the same as the app's
    /// camera.
    #[serde(default)]
    pub yaw: Option<f32>,
    /// The camera's tilt, in radians. Negative values look down. By default, the same as the
    /// app's camera.
    #[serde(default)]
    pub pitch: Option<f32>,
    /// Where the light comes from. By default, it comes from the camera, so that any side is
    /// well lit.
    #[serde(default)]
    pub lighting: Lighting,
    /// The image's width in pixels, at most 4096. The default is 1024.
    #[serde(default)]
    pub width: Option<u32>,
    /// The image's height in pixels, at most 4096. The default is 768.
    #[serde(default)]
    pub height: Option<u32>,
}

/// What a render is framed on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    /// The pipeline's result, or the output of the previewed step, framed on its solid.
    #[default]
    Result,
    /// The source mesh.
    Source,
    /// The source mesh and the result, side by side.
    Both,
}

/// Where a render's light comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Lighting {
    /// From over the camera's shoulder, whichever side it looks from.
    #[default]
    Camera,
    /// From the app's own lights, as the user has set them. They are fixed, with the front as
    /// the brightest side, unless the user has made them follow the app's camera.
    Scene,
}

/// Changes how the preview draws the result. Only the fields that are given change. Answers with
/// how the result is now drawn. With no fields, it only answers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ViewParams {
    /// What the preview shows of the result.
    #[serde(default)]
    pub mode: Option<PreviewMode>,
    /// A section through the result, which shows its inside.
    #[serde(default)]
    pub section: Option<SectionParams>,
    /// The thickness below which the `thin_walls` mode marks a wall, in model units. Set it to
    /// the thinnest wall that the printer can make. It must be more than zero.
    #[serde(default)]
    pub thin_wall: Option<f32>,
}

/// How the preview draws the result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PreviewMode {
    /// The surface, with lighting.
    #[default]
    Shaded,
    /// Colours every ray through the grid by how many samples of the field it took: blue for
    /// few, green for more, and red for many. This shows where the field is costly to draw.
    StepCount,
    /// The surface, with lighting, and with walls thinner than `thin_wall` marked. The thinnest
    /// walls are red, changing through orange to yellow close to the limit. A wall's thickness
    /// is measured straight in from the surface.
    ThinWalls,
    /// An x-ray of the solid. Every ray through the grid is shaded by how much of it is inside
    /// the solid, from dark blue for a little to white for a lot. It shows cavities, walls,
    /// stray specks and holes without a section. Red marks places where the grid's edge is
    /// inside the solid, which is an error in the field's sign, usually caused by a mesh with
    /// holes.
    Sign,
}

/// Changes the section. Only the fields that are given change.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SectionParams {
    /// Whether the section is on.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Turns the plane perpendicular to this axis.
    #[serde(default)]
    pub axis: Option<Axis>,
    /// Turns the plane to face this direction in the model's space, at any tilt. The vector can
    /// have any length. If `axis` is also given, `direction` takes precedence.
    #[serde(default)]
    pub direction: Option<[f32; 3]>,
    /// Whether to cut away the other side instead.
    #[serde(default)]
    pub flipped: Option<bool>,
    /// Where the plane crosses the grid, along the direction it faces. At 0 it just touches the
    /// near end of the grid, and at 1 the far end. Along an axis, 0 is the grid's low side and 1
    /// its high side.
    #[serde(default)]
    pub position: Option<f32>,
}

/// An axis of the model's own space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    #[default]
    X,
    Y,
    Z,
}

/// How the preview currently draws the result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ViewState {
    /// What the preview shows of the result.
    pub mode: PreviewMode,
    /// The section through the result.
    pub section: SectionState,
    /// The thickness below which the `thin_walls` mode marks a wall, in model units. It is set
    /// to four voxels when a model opens, and there is none before that.
    pub thin_wall: Option<f32>,
}

/// A section: a plane through the model that cuts the result. The side that its direction points
/// to is cut away, unless the section is flipped. The plane shows the field where it crosses:
/// opaque blue inside the solid, and half see-through orange outside. It has a line for every 8
/// voxels of distance, and a white line on the surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SectionState {
    /// Whether the section is on.
    pub enabled: bool,
    /// The axis that the plane is perpendicular to, or none when it is tilted.
    pub axis: Option<Axis>,
    /// The direction that the plane faces, as a unit vector in the model's space.
    pub direction: [f32; 3],
    /// Whether the other side is cut away instead.
    pub flipped: bool,
    /// Where the plane crosses the grid along its direction, from 0 to 1.
    pub position: f32,
}
