//! What the raymarched preview shows of a field: the view, its scales and its colours.

use bevy::prelude::*;

/// What the raymarched preview shows. One setting for every preview.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewView {
    /// The surface, lit like the mesh.
    #[default]
    Shaded,
    /// Every ray through the grid, coloured by how many times it sampled the field: blue for
    /// none, through green, to red at [`STEP_COUNT_SCALE`] or more. Misses are drawn too.
    StepCount,
    /// The surface, lit, with walls thinner than [`ThinWalls::threshold`] marked: red where
    /// thinnest, through orange to yellow near the threshold. A wall's thickness is how far
    /// it reaches straight in from the surface, along the surface's normal.
    ThinWalls,
    /// An x-ray of the field's sign: every ray through the grid shaded by how much of it is
    /// inside the solid, from dark blue for a little to white past [`SIGN_SCALE_VOXELS`]
    /// voxels, so cavities, walls and stray specks show without a section. Rays that meet
    /// the inside where they enter or leave the grid are red: the grid has a margin, so
    /// the field should be outside there, and inside is a sign error. Rays wholly outside
    /// are not drawn.
    Sign,
}

impl PreviewView {
    /// The number the shader knows the view by.
    pub(crate) fn shader_value(self) -> u32 {
        match self {
            Self::Shaded => 0,
            Self::StepCount => 1,
            Self::ThinWalls => 2,
            Self::Sign => 3,
        }
    }
}

/// The colour a preview draws the model's surface in, before it is lit, as set when the model
/// is first drawn. Near grey, so its shading tells its shape and the colours of the views and
/// the section stand out.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct SurfaceColor(pub Color);

impl Default for SurfaceColor {
    fn default() -> Self {
        Self(Color::srgb(0.74, 0.72, 0.69))
    }
}

/// The thickness under which [`PreviewView::ThinWalls`] marks a wall, in model units: a
/// printer's thinnest wall. It is set to [`THIN_WALL_DEFAULT_VOXELS`] voxels when a model
/// opens, as models come in any units.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct ThinWalls {
    /// `None` until a model has opened.
    pub threshold: Option<f32>,
}

/// The thin-wall threshold a model opens with, in its grid's voxels.
pub const THIN_WALL_DEFAULT_VOXELS: f32 = 4.0;

/// Samples of the field at which the step-count view is fully red.
pub const STEP_COUNT_SCALE: u32 = 128;

/// The length inside the solid, in voxels, at which the sign view is two thirds of the way
/// from [`SIGN_THIN_COLOR`] to [`SIGN_THICK_COLOR`]: light falls off through the solid as
/// through tinted glass, so a wall a few voxels thick shows faintly and a solid part
/// brightly.
pub const SIGN_SCALE_VOXELS: f32 = 16.0;

/// The sign view's colour where a ray is barely inside, in linear light. Kept in step with
/// `raymarch::views`.
pub const SIGN_THIN_COLOR: [f32; 3] = [0.02, 0.06, 0.25];

/// The sign view's colour where a ray is long inside, in linear light.
pub const SIGN_THICK_COLOR: [f32; 3] = [0.85, 0.95, 1.0];

/// The sign view's colour where a ray meets the inside at the grid's edge, in linear light.
pub const SIGN_EDGE_COLOR: [f32; 3] = [1.0, 0.1, 0.05];
