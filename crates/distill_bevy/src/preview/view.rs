//! What the raymarched preview shows of a field: its views, and their scales and colours.

use bevy::prelude::*;

/// What the raymarched preview shows. There is one setting for all previews.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PreviewView {
    /// The surface, lit in the same way as the mesh.
    #[default]
    Shaded,
    /// Every ray through the grid, coloured by how many times it sampled the field. The colours
    /// go from blue for none, through green, to red for [`STEP_COUNT_SCALE`] or more. Rays that
    /// hit nothing are drawn too.
    StepCount,
    /// The lit surface, with walls thinner than [`ThinWalls::threshold`] marked. The thinnest
    /// are red, and the colour goes through orange to yellow near the threshold. The thickness
    /// of a wall is measured straight inwards from the surface, along its normal.
    ThinWalls,
    /// An x-ray of the field's sign. Every ray through the grid is shaded by how much of it is
    /// inside the solid, from dark blue for a little to white past [`SIGN_SCALE_VOXELS`] voxels.
    /// This shows cavities, walls and stray specks without a section.
    ///
    /// A ray is red if it is inside the solid where it enters or leaves the grid. The grid has a
    /// margin, so the field should be outside there, and this means that a sign is wrong. Rays
    /// that are outside all the way are not drawn.
    Sign,
}

impl PreviewView {
    /// The name of the entry point in `raymarcher.frag.wesl` that draws this view.
    pub(super) fn entry_point(self) -> &'static str {
        match self {
            Self::Shaded => "draw_shaded",
            Self::StepCount => "draw_step_count",
            Self::ThinWalls => "draw_thin_walls",
            Self::Sign => "draw_sign",
        }
    }
}

/// The colour of the model's surface in a preview, before it is lit. It is set when the model is
/// first drawn. It is close to grey, so that the shading shows the shape well and the colours of
/// the views and the section stand out.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct SurfaceColor(pub Color);

impl Default for SurfaceColor {
    fn default() -> Self {
        Self(Color::srgb(0.74, 0.72, 0.69))
    }
}

/// Walls thinner than this are marked by [`PreviewView::ThinWalls`], in model units. It stands
/// for the thinnest wall that a printer can make. When a model opens, it is set to a few voxels, because
/// models can be in any units.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct ThinWalls {
    /// `None` until a model has opened.
    pub threshold: Option<f32>,
}

/// The threshold for thin walls when a model opens, in voxels of its grid.
pub const THIN_WALL_DEFAULT_VOXELS: f32 = 4.0;

/// The number of samples of the field at which the step-count view is completely red.
pub const STEP_COUNT_SCALE: u32 = 128;

/// The length inside the solid, in voxels, at which the sign view is two thirds of the way from
/// [`SIGN_THIN_COLOR`] to [`SIGN_THICK_COLOR`]. The colour changes in the same way as light
/// fades in tinted glass, so a wall of a few voxels is faint and a solid part is bright.
pub const SIGN_SCALE_VOXELS: f32 = 16.0;

/// The sign view's colour for a ray that is barely inside, in linear light. Must match
/// `raymarch::views`.
pub const SIGN_THIN_COLOR: [f32; 3] = [0.02, 0.06, 0.25];

/// The sign view's colour for a ray with a long part inside, in linear light.
pub const SIGN_THICK_COLOR: [f32; 3] = [0.85, 0.95, 1.0];

/// The sign view's colour for a ray that is inside the solid at the grid's edge, in linear
/// light.
pub const SIGN_EDGE_COLOR: [f32; 3] = [1.0, 0.1, 0.05];
