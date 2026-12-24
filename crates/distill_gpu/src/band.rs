//! How far from its surface a field holds exact values.

use bytemuck::{Pod, Zeroable};

/// How far from its surface a field holds its values in bricks, in voxels: inside it and
/// outside it. A field a step reads holds as far as the step reads it. Mirrors `Band` in
/// `sparse.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Band {
    pub inside: f32,
    pub outside: f32,
}

impl Band {
    /// As far as reading the surface and its normals needs, and no further: the band
    /// `distill_core`'s sparse fields hold.
    pub const SURFACE: Self = Self {
        inside: distill_core::sparse::BAND_VOXELS,
        outside: distill_core::sparse::BAND_VOXELS,
    };

    /// Of a field that is exact everywhere, bricks or none, as a [`crate::BlankFields`] one is.
    pub const EVERYWHERE: Self = Self {
        inside: f32::MAX,
        outside: f32::MAX,
    };

    /// The band a step's input holds for the step, whose output holds `self`, and which
    /// reads its input up to `inside` voxels further inside its surface and `outside`
    /// further outside: the step reads its input where its output's band is, and there the
    /// input is within the output's band, either way, and that much further.
    pub fn read_by(self, inside: f32, outside: f32) -> Self {
        let either = self.inside.max(self.outside);
        Self {
            inside: either + inside.max(0.0),
            outside: either + outside.max(0.0),
        }
    }

    /// The band holding both `self` and `other`.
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
