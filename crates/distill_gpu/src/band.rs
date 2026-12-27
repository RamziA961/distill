//! How far from its surface a field holds exact values.

use bytemuck::{Pod, Zeroable};

/// How far from its surface a field holds exact values in bricks, in voxels, both inside the
/// surface and outside it. A field that a step reads must hold values as far as the step reads.
/// This mirrors `Band` in `sparse.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Band {
    pub inside: f32,
    pub outside: f32,
}

impl Band {
    /// The band needed to read the surface and its normals, and no more. `distill_core`'s sparse
    /// fields hold the same band.
    pub const SURFACE: Self = Self {
        inside: distill_core::sparse::BAND_VOXELS,
        outside: distill_core::sparse::BAND_VOXELS,
    };

    /// The band of a field that is exact everywhere, with or without bricks, such as one made by
    /// [`crate::BlankFields`].
    pub const EVERYWHERE: Self = Self {
        inside: f32::MAX,
        outside: f32::MAX,
    };

    /// The band that a step's input must hold, if the step's output holds `self`. `inside` and
    /// `outside` are how many voxels further from the surface the step reads its input, on each
    /// side.
    ///
    /// The step reads its input at every point in its output's band. At those points, the input
    /// can be anywhere within that band on either side of its own surface, and the step can read
    /// further by the given amounts.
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
