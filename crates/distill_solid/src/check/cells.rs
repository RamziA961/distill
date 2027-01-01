//! Finds what is near a point.

use glam::{DVec3, IVec3};
use rustc_hash::FxHashMap;

/// Things that are somewhere in space, sorted into cubes.
pub(super) struct Cells<T> {
    /// How wide the cubes are.
    width: f64,
    things: FxHashMap<IVec3, Vec<T>>,
}

impl<T: Copy + PartialEq> Cells<T> {
    /// Starts empty, with cubes that are `width` wide.
    pub fn new(width: f64) -> Self {
        Self {
            width,
            things: FxHashMap::default(),
        }
    }

    /// Adds something that is at `place`. It can be at several.
    pub fn add(&mut self, place: DVec3, thing: T) {
        let things = self.things.entry(self.cube(place)).or_default();
        if !things.contains(&thing) {
            things.push(thing);
        }
    }

    /// Everything that is no further from `point` than a cube is wide, and some that is a little
    /// further. This can give a thing several times.
    pub fn near(&self, point: DVec3) -> impl Iterator<Item = T> {
        let cube = self.cube(point);
        let around = (-1..=1).flat_map(move |x| {
            (-1..=1).flat_map(move |y| (-1..=1).map(move |z| cube + IVec3::new(x, y, z)))
        });
        (around.filter_map(|cube| self.things.get(&cube)).flatten()).copied()
    }

    fn cube(&self, point: DVec3) -> IVec3 {
        (point / self.width).floor().as_ivec3()
    }
}
