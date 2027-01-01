//! Random numbers and triangles for tests, which are the same on every run.

use glam::Vec3;

use crate::geometry::Triangle;

/// Gives random numbers. The same seed, which cannot be 0, always gives the same ones.
pub(crate) struct Random(pub u32);

impl Random {
    /// The next number, from 0 to 1.
    pub fn number(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32
    }

    /// A point in the cube from 0 to 1.
    pub fn point(&mut self) -> Vec3 {
        Vec3::new(self.number(), self.number(), self.number())
    }
}

/// Small triangles scattered in a 10-unit cube.
pub(crate) fn scattered(count: usize) -> Vec<Triangle> {
    let mut random = Random(0x2545_f491);
    (0..count)
        .map(|_| {
            let a = 10.0 * random.point();
            Triangle::new(a, a + random.point(), a + random.point())
        })
        .collect()
}
