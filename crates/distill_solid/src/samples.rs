//! Points on the model, one for each triangle of its mesh.
//!
//! The triangles only say roughly where the surface is, and which parts of it are next to each
//! other. The points themselves are moved onto the surface.

use std::collections::VecDeque;

use distill_core::{Distances, Probe, TriangleMesh};
use glam::{DVec3, Vec3};
use rustc_hash::FxHashSet;

/// How far past a border something is looked at, in voxels.
const PAST_BORDER: f64 = 2.5;

/// The most that a point is moved in the end, in voxels. At an edge, the slope can be wrong.
const MOST_MOVED: f32 = 0.01;

/// The most samples that a surface is fitted to.
const ENOUGH: usize = 400;

/// Two neighbours that face more alike than this, as the cosine of the angle between them, have no
/// edge between them.
pub(crate) const SMOOTH: f64 = 0.97;

/// The samples of a model. Each has a number, which is that of its triangle.
pub(crate) struct Samples {
    pub points: Vec<DVec3>,
    /// The way the surface faces, out of the solid. It is zero where that is unclear.
    pub normals: Vec<DVec3>,
    pub areas: Vec<f64>,
    /// The samples across each side of the triangle.
    pub beside: Vec<[Option<u32>; 3]>,
    pub voxel: f64,
    /// How far a sample can be from the surface that it lies on, as no number is exact.
    pub precision: f64,
}

impl Samples {
    /// Takes them from `mesh`, whose triangles are about as large as `voxel`.
    pub async fn take<S: Distances>(
        mesh: &TriangleMesh,
        voxel: f32,
        surface: &mut S,
    ) -> Result<Self, S::Error> {
        let mut probe = Probe::new(surface, voxel);
        let middles = mesh.iter_triangles().map(|t| t.centroid()).collect();
        let mut points = probe.onto_surface(middles).await?;
        let slopes = probe.slopes(&points).await?;
        // Where the field changes slowly, a small value can still be far from the surface. The slope
        // says how far, so each point is moved once more.
        let distances = probe.distances(&points).await?;
        for ((point, slope), distance) in points.iter_mut().zip(&slopes).zip(distances) {
            let by = distance / slope.length();
            if by.abs() < MOST_MOVED * voxel {
                *point -= by * slope.normalize();
            }
        }
        let normals = (slopes.into_iter())
            .map(|slope| slope.as_dvec3().normalize_or_zero())
            .collect();
        let furthest = points
            .iter()
            .map(|p| p.abs().max_element())
            .fold(0.0, f32::max);
        let voxel = f64::from(voxel);
        Ok(Self {
            points: points.into_iter().map(Vec3::as_dvec3).collect(),
            normals,
            areas: (mesh.iter_triangles())
                .map(|t| f64::from(t.area_normal().length()))
                .collect(),
            beside: mesh.neighbours(),
            voxel,
            // A script adds and multiplies positions many times, and each time rounds the result.
            precision: 2.0 * f64::from(Probe::<S>::SETTLED) * voxel
                + 8.0 * f64::from(f32::EPSILON * furthest),
        })
    }

    /// How many samples there are.
    pub fn len(&self) -> usize {
        self.points.len()
    }

    /// Where a sample is, and the way the surface faces there.
    pub fn at(&self, sample: u32) -> (DVec3, DVec3) {
        (self.points[sample as usize], self.normals[sample as usize])
    }

    /// The samples next to `sample`.
    pub fn next_to(&self, sample: u32) -> impl Iterator<Item = u32> + use<> {
        self.beside[sample as usize].into_iter().flatten()
    }

    /// Whether the surface goes from one sample to the other without an edge.
    pub fn is_smooth(&self, one: u32, other: u32) -> bool {
        self.normals[one as usize].dot(self.normals[other as usize]) > SMOOTH
    }

    /// The area of the triangles of `samples`.
    pub fn area(&self, samples: &[u32]) -> f64 {
        samples.iter().map(|s| self.areas[*s as usize]).sum()
    }

    /// The points and normals of `samples`.
    pub fn patch(&self, samples: &[u32]) -> Patch {
        Patch {
            points: samples.iter().map(|s| self.points[*s as usize]).collect(),
            normals: samples.iter().map(|s| self.normals[*s as usize]).collect(),
        }
    }

    /// The points of `samples`, or of enough of them to fit a surface to.
    pub fn some_points(&self, samples: &[u32]) -> Vec<DVec3> {
        (samples.iter())
            .step_by(samples.len().div_ceil(ENOUGH))
            .map(|sample| self.points[*sample as usize])
            .collect()
    }

    /// About `count` samples around `sample`, without going over an edge.
    pub fn around(&self, sample: u32, count: usize) -> Vec<u32> {
        let mut found = vec![sample];
        let mut next = 0;
        while next < found.len() && found.len() < count {
            for beside in self.next_to(found[next]) {
                if self.is_smooth(found[next], beside) && !found.contains(&beside) {
                    found.push(beside);
                }
            }
            next += 1;
        }
        found
    }

    /// The samples around `sample` that are no further than `reach` from it, also over an edge.
    pub fn near(&self, sample: u32, reach: f64) -> Vec<u32> {
        let from = self.points[sample as usize];
        let mut seen = FxHashSet::from_iter([sample]);
        let mut found = vec![sample];
        let mut next = 0;
        while next < found.len() {
            for beside in self.next_to(found[next]) {
                if self.points[beside as usize].distance(from) <= reach && seen.insert(beside) {
                    found.push(beside);
                }
            }
            next += 1;
        }
        found
    }

    /// Follows the surface past the smooth borders of `samples`, for a few voxels. Gives each
    /// sample that it finds, with its distance from the border.
    pub fn past_border(&self, samples: &[u32], is_inside: impl Fn(u32) -> bool) -> Vec<(u32, f64)> {
        let mut seen = FxHashSet::default();
        let mut queue = VecDeque::new();
        let mut found = Vec::new();
        for &sample in samples {
            queue.extend(self.next_to(sample).map(|next| (next, sample, sample)));
        }
        while let Some((sample, from, border)) = queue.pop_front() {
            if is_inside(sample) || !self.is_smooth(sample, from) || !seen.insert(sample) {
                continue;
            }
            let far = self.points[sample as usize].distance(self.points[border as usize]);
            if far > PAST_BORDER * self.voxel {
                continue;
            }
            found.push((sample, far));
            queue.extend(self.next_to(sample).map(|next| (next, sample, border)));
        }
        found
    }
}

/// Some points on a surface, and the way it faces at each.
pub(crate) struct Patch {
    pub points: Vec<DVec3>,
    pub normals: Vec<DVec3>,
}

impl Patch {
    /// The average of the points. It is not on the surface if that is round.
    pub fn middle(&self) -> DVec3 {
        self.points.iter().sum::<DVec3>() / self.points.len() as f64
    }
}
