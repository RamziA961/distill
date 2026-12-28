//! How far from its surface a field holds exact values.

use bytemuck::{Pod, Zeroable};

/// How far from its surface a field has bricks, in voxels, on the inside and on the outside.
///
/// Values in bricks are exact, and values further away are only estimates. This matters when a step
/// looks further than the surface itself. To hollow a model with a wall 10 voxels thick, a step
/// needs exact values 10 voxels deep, so its input must have a band at least that wide. A wider
/// band takes more memory, so each field gets only as much as the next step needs.
// This mirrors `Band` in `sparse.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Band {
    /// How far the bricks reach into the solid.
    pub inside: f32,
    /// How far the bricks reach out of the solid.
    pub outside: f32,
}

impl Band {
    /// Just enough to draw the surface and to know which way it faces. Every field has at least
    /// this.
    pub const SURFACE: Self = Self {
        inside: distill_core::BAND_VOXELS,
        outside: distill_core::BAND_VOXELS,
    };

    /// For a field whose values are all exact, even without bricks, such as one made by
    /// [`BlankFields`](crate::BlankFields).
    pub const EVERYWHERE: Self = Self {
        inside: f32::MAX,
        outside: f32::MAX,
    };

    /// The band that a step's input needs, for its output to have the band `self`. `inside` and
    /// `outside` are how many voxels further from the surface the step reads, on each side. A rough
    /// look measures this, as [`Reads`](crate::Reads).
    ///
    /// A step can move the surface, so a point that is inside in the output can be outside in the
    /// input. Each side is therefore as wide as the wider side of `self`, plus how much further the
    /// step reads.
    pub fn read_by(self, inside: f32, outside: f32) -> Self {
        let either = self.inside.max(self.outside);
        Self {
            inside: either + inside.max(0.0),
            outside: either + outside.max(0.0),
        }
    }

    /// The smallest band that holds both `self` and `other`.
    pub fn max(self, other: Self) -> Self {
        Self {
            inside: self.inside.max(other.inside),
            outside: self.outside.max(other.outside),
        }
    }
}

impl Default for Band {
    fn default() -> Self {
        Self::SURFACE
    }
}
