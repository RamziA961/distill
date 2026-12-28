//! A distance on each side of a box.

use bevy::prelude::*;
use distill_core::Aabb;

/// The names of a grid's faces, in the order that [`Sides::face`] uses.
pub const FACE_NAMES: [&str; 6] = ["-x", "+x", "-y", "+y", "-z", "+z"];

/// A distance on each side of a box. `low` is below its minimum on each axis, and `high` is
/// above its maximum.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sides {
    /// The distances below the minimum, along x, y and z.
    pub low: Vec3,
    /// The distances above the maximum, along x, y and z.
    pub high: Vec3,
}

impl Sides {
    /// No distance on any side.
    pub const ZERO: Self = Self::splat(0.0);

    /// The same distance on every side.
    pub const fn splat(value: f32) -> Self {
        Self {
            low: Vec3::splat(value),
            high: Vec3::splat(value),
        }
    }

    /// `bounds`, enlarged by this much on each side.
    pub fn around(&self, bounds: &Aabb) -> Aabb {
        Aabb::new(bounds.min - self.low, bounds.max + self.high)
    }

    /// How far `solid` reaches past `mesh` on each side. This is negative on a side where it
    /// ends before the mesh does.
    pub(super) fn reached(solid: &Aabb, mesh: &Aabb) -> Self {
        Self {
            low: mesh.min - solid.min,
            high: solid.max - mesh.max,
        }
    }

    /// The distance on the face number `face`, in the same order as
    /// [`distill_gpu::FaceReport::lowest`]: -x, +x, -y, +y, -z, +z.
    pub fn face(&self, face: usize) -> f32 {
        let side = if face.is_multiple_of(2) {
            self.low
        } else {
            self.high
        };
        side[face / 2]
    }

    pub(super) fn face_mut(&mut self, face: usize) -> &mut f32 {
        let side = if face.is_multiple_of(2) {
            &mut self.low
        } else {
            &mut self.high
        };
        &mut side[face / 2]
    }

    pub(super) fn map(self, f: impl Fn(f32) -> f32) -> Self {
        Self {
            low: self.low.map(&f),
            high: self.high.map(&f),
        }
    }

    pub(super) fn zip(self, other: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        let zip = |a: Vec3, b: Vec3| Vec3::new(f(a.x, b.x), f(a.y, b.y), f(a.z, b.z));
        Self {
            low: zip(self.low, other.low),
            high: zip(self.high, other.high),
        }
    }
}
