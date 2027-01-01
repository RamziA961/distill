//! The faces while they are being found.

use std::collections::VecDeque;

use super::Face;
use crate::{
    samples::Samples,
    surface::{Fit, Surface},
};

/// Which samples were proved to lie on which face so far.
pub(super) struct Draft<'a> {
    pub samples: &'a Samples,
    /// The face that each sample lies on.
    pub of: Vec<Option<u32>>,
    pub list: Vec<Face>,
}

impl<'a> Draft<'a> {
    /// Starts without any faces.
    pub fn new(samples: &'a Samples) -> Self {
        Self {
            samples,
            of: vec![None; samples.len()],
            list: Vec::new(),
        }
    }

    /// Adds a face with these `samples`.
    pub fn add(&mut self, face: Face, samples: &[u32]) {
        let number = self.list.len() as u32;
        for sample in samples {
            self.of[*sample as usize] = Some(number);
        }
        self.list.push(face);
    }

    /// The face that `samples` make on `surface`.
    pub fn describe(&self, surface: Surface, samples: &[u32]) -> Face {
        let patch = self.samples.patch(samples);
        let facing = (patch.points.iter().zip(&patch.normals))
            .map(|(point, normal)| surface.normal(*point).dot(*normal));
        Face {
            surface,
            faces_out: facing.sum::<f64>() > 0.0,
            area: self.samples.area(samples),
            off: Fit::of(&surface, &patch.points).most,
        }
    }

    /// The same surface with round numbers, if it fits `samples` as well.
    pub fn tidied(&self, surface: Surface, samples: &[u32]) -> Surface {
        let points = self.samples.patch(samples).points;
        surface.tidied(&points, self.samples.voxel, self.samples.precision)
    }

    /// The samples of each face.
    pub fn members(&self) -> Vec<Vec<u32>> {
        let mut members = vec![Vec::new(); self.list.len()];
        for (sample, face) in (0..).zip(&self.of) {
            if let Some(face) = face {
                members[*face as usize].push(sample);
            }
        }
        members
    }

    /// Removes the faces for which `keep` is not true. Their samples have no face then.
    pub fn retain(&mut self, keep: &[bool]) {
        let mut next = 0..;
        let new: Vec<Option<u32>> = (keep.iter())
            .map(|keep| keep.then(|| next.next().expect("numbers do not end")))
            .collect();
        for face in &mut self.of {
            *face = face.and_then(|face| new[face as usize]);
        }
        let mut keep = keep.iter();
        self.list.retain(|_| *keep.next().expect("one for each"));
    }
}

/// Groups of samples that are next to each other and have the same face in `of`, or none.
pub(super) fn connected(samples: &Samples, of: &[Option<u32>]) -> Vec<Vec<u32>> {
    let mut seen = vec![false; of.len()];
    let mut groups = Vec::new();
    for start in 0..of.len() as u32 {
        if std::mem::replace(&mut seen[start as usize], true) {
            continue;
        }
        let mut group = Vec::new();
        let mut queue = VecDeque::from([start]);
        while let Some(sample) = queue.pop_front() {
            group.push(sample);
            for next in samples.next_to(sample) {
                if of[next as usize] == of[start as usize]
                    && !std::mem::replace(&mut seen[next as usize], true)
                {
                    queue.push_back(next);
                }
            }
        }
        groups.push(group);
    }
    groups
}
