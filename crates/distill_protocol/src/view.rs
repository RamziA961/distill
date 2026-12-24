//! Looking at the app: the camera, renders, screenshots, and how the preview is drawn.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Region;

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

/// Renders `subject` alone, without the editor, the gizmos or the other model, into a PNG:
/// from a camera of its own, turned as the app's camera is unless told otherwise, and
/// framed on the subject. The preview's mode and section show as they are set. The app's
/// own camera and window do not change.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderParams {
    /// Where to write the PNG. By default `render.png` in a new folder in `temp/`.
    #[serde(default)]
    pub path: Option<PathBuf>,
    /// What to frame. By default the result.
    #[serde(default)]
    pub subject: Subject,
    /// Frame only what of the subject lies in this box, in model units, to look at it
    /// closely: `{"min": [null, 0.5, null]}` is everything above y = 0.5. What is in front of
    /// it still hides it. By default everything.
    #[serde(default)]
    pub region: Option<Region>,
    /// The turn around the vertical axis, in radians. By default the app's camera's.
    #[serde(default)]
    pub yaw: Option<f32>,
    /// The tilt, in radians; negative looks down. By default the app's camera's.
    #[serde(default)]
    pub pitch: Option<f32>,
    /// Where the light comes from. By default the camera, so any side is well lit.
    #[serde(default)]
    pub lighting: Lighting,
    /// The image's width in pixels, at most 4096. By default 1024.
    #[serde(default)]
    pub width: Option<u32>,
    /// The image's height in pixels, at most 4096. By default 768.
    #[serde(default)]
    pub height: Option<u32>,
}

/// What a render frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    /// The pipeline's result, or the previewed step's, framed on its solid.
    #[default]
    Result,
    /// The source mesh, drawn only with the app's `distill-dev` feature.
    Source,
    /// Both, side by side, only with the app's `distill-dev` feature.
    Both,
}

/// Where a render's light comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Lighting {
    /// Over the camera's shoulder, whichever side it looks from.
    #[default]
    Camera,
    /// The app's own lights, as the user has them: fixed, with the front the brightest side,
    /// unless they were turned on to follow the app's camera.
    Scene,
}

/// Changes how the preview draws the result by whichever fields are given, and answers
/// with how it is drawn. With none, it only answers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ViewParams {
    #[serde(default)]
    pub mode: Option<PreviewMode>,
    /// A section through the result, to see inside it.
    #[serde(default)]
    pub section: Option<SectionParams>,
    /// The thickness under which the `thin_walls` mode marks a wall, in model units: the
    /// thinnest wall the print can hold. More than zero.
    #[serde(default)]
    pub thin_wall: Option<f32>,
}

/// How the preview draws the result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PreviewMode {
    /// The surface, lit.
    #[default]
    Shaded,
    /// Every ray through the grid coloured by how many samples of the field it took: blue
    /// for few, through green, to red for many. Shows where the field is costly to draw.
    StepCount,
    /// The surface, lit, with walls thinner than `thin_wall` marked: red where thinnest,
    /// through orange to yellow near it. A wall's thickness is how far it reaches straight
    /// in from the surface.
    ThinWalls,
    /// An x-ray of the field's sign: every ray through the grid shaded by how much of it is
    /// inside the solid, dark blue for a little through to white for a lot, so cavities,
    /// walls, stray specks and holes in the solid show without a section. Red where the
    /// grid's edge is inside, which is a sign error, usually from a mesh with holes.
    Sign,
}

/// Changes the section by whichever fields are given.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SectionParams {
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Turns the plane square to an axis.
    #[serde(default)]
    pub axis: Option<Axis>,
    /// Turns the plane to face this way, tilted any way, in the model's space; it need not
    /// be a unit vector. Given with `axis`, this wins.
    #[serde(default)]
    pub direction: Option<[f32; 3]>,
    #[serde(default)]
    pub flipped: Option<bool>,
    /// Where the plane crosses the grid along the way it faces, from 0 where it first
    /// touches the grid to 1 where it last does: along an axis, 0 at the grid's low side
    /// and 1 at its high side.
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

/// How the preview draws the result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ViewState {
    pub mode: PreviewMode,
    pub section: SectionState,
    /// The thickness under which the `thin_walls` mode marks a wall, in model units; set
    /// to four voxels when a model opens, none before.
    pub thin_wall: Option<f32>,
}

/// A section: a plane through the model's space that cuts the result, the side its
/// direction points to cut away unless flipped. The plane shows the field where it crosses:
/// opaque blue inside the solid, half see-through orange outside, with a line every 8
/// voxels of distance and a white line on the surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SectionState {
    pub enabled: bool,
    /// The axis the plane is square to, or none when it is tilted.
    pub axis: Option<Axis>,
    /// The way the plane faces, a unit vector in the model's space.
    pub direction: [f32; 3],
    pub flipped: bool,
    /// Where the plane crosses the grid along its direction, from 0 to 1.
    pub position: f32,
}
