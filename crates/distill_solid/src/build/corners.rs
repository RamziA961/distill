//! Finds the corners of a solid.

use std::collections::BTreeMap;

use glam::DVec3;

use super::{
    ALLOWED, Builder, MOST_MOVED,
    contact::Contact,
    meet::{Meeting, facing},
    outline::AROUND_CROSSING,
};
use crate::{problem::Problem, solid::Curve};

/// Two corners of the mesh that come out closer together than this are one corner, in voxels.
const SAME_CORNER: f64 = 0.02;

/// The mesh cannot tell faces apart that are closer together than this, in voxels.
const TOGETHER: f64 = 1.0;

/// The corners of a solid.
pub(super) struct Corners {
    pub points: Vec<DVec3>,
    /// The corner at each junction of the mesh. Several junctions can be one corner.
    pub at: BTreeMap<u32, usize>,
}

impl Builder<'_> {
    /// Where the edges between two faces cross, which is where the faces touch in a single point, as
    /// two bores of the same size do.
    pub(super) fn crossings(&self) -> Vec<DVec3> {
        let voxel = self.voxel();
        let mut crossings: Vec<DVec3> = Vec::new();
        for contact in &self.contacts {
            let [one, other] = contact.meeting.surfaces[..] else {
                continue;
            };
            if contact.meeting.is_smooth() {
                continue;
            }
            let places = contact.path.points();
            let alike = |place: &DVec3| facing([&one, &other], *place);
            for (i, place) in places.iter().enumerate() {
                // Where the faces are most alike, compared with the places beside it.
                let mut beside = places[i.saturating_sub(1)..places.len().min(i + 2)].iter();
                if beside.any(|other| alike(other) > alike(place)) {
                    continue;
                }
                let meeting = Meeting::in_point(*place, vec![one, other], voxel);
                let point = meeting.near(*place);
                let is_crossing = meeting.is_smooth()
                    && meeting.off(point) < ALLOWED * voxel
                    && point.distance(*place) < AROUND_CROSSING * voxel;
                if is_crossing && crossings.iter().all(|known| known.distance(point) > voxel) {
                    crossings.push(point);
                }
            }
        }
        crossings
    }

    /// The corner at each junction.
    pub(super) fn corners(&self) -> Result<Corners, Vec<Problem>> {
        let mut seams: BTreeMap<u32, Vec<&Curve>> = BTreeMap::new();
        for contact in &self.contacts {
            for vertex in contact.ends {
                seams.entry(vertex).or_default().extend(&contact.seam);
            }
        }
        // The junctions that are one corner, and where that is. More faces meet there than each of
        // the junctions knows.
        let mut groups: Vec<(DVec3, Vec<u32>)> = Vec::new();
        let mut problems = Vec::new();
        for vertex in self.outline.junctions.keys() {
            let place = self.faces.net.place(*vertex);
            let (meeting, _) = self.meeting_at(&[*vertex], place, &seams);
            let point = meeting.near(place);
            if !self.can_be_at(place, point, &meeting) {
                problems.push(Problem::Corner(place));
            }
            let same = |other: DVec3| other.distance(point) < SAME_CORNER * self.voxel();
            match groups.iter_mut().find(|(other, _)| same(*other)) {
                Some((_, vertices)) => vertices.push(*vertex),
                None => groups.push((point, vec![*vertex])),
            }
        }
        let mut corners = Corners {
            points: Vec::new(),
            at: BTreeMap::new(),
        };
        for (point, vertices) in groups {
            let (meeting, allowed) = self.meeting_at(&vertices, point, &seams);
            let point = meeting.near(point);
            if meeting.off(point) > allowed {
                problems.push(Problem::Corner(point));
            }
            let corner = corners.points.len();
            corners.points.push(point);
            corners.at.extend(vertices.iter().map(|at| (*at, corner)));
        }
        if problems.is_empty() {
            Ok(corners)
        } else {
            Err(problems)
        }
    }

    /// The surfaces and seams that meet at some junctions which are one corner near `place`, and how
    /// far that can be from them.
    fn meeting_at(
        &self,
        junctions: &[u32],
        place: DVec3,
        seams: &BTreeMap<u32, Vec<&Curve>>,
    ) -> (Meeting, f64) {
        let parts: Vec<usize> = (junctions.iter())
            .flat_map(|vertex| &self.outline.junctions[vertex])
            .copied()
            .collect();
        let around = self.around(&parts);
        let seams = (junctions.iter())
            .filter_map(|vertex| seams.get(vertex))
            .flatten();
        let meeting = Meeting::in_point(place, around.surfaces, self.voxel())
            .with_seams(seams.map(|seam| (*seam).clone()).collect());
        (meeting, around.allowed)
    }

    /// Whether a place of the mesh can be the corner at `point`, where the surfaces of `meeting` do.
    /// Where faces touch, they stay so close together that the mesh has their corner many voxels
    /// away.
    fn can_be_at(&self, place: DVec3, point: DVec3, meeting: &Meeting) -> bool {
        place.distance(point) < MOST_MOVED * self.voxel()
            || meeting.surfaces.len() > 2
                && (0..8)
                    .map(|i| place.lerp(point, f64::from(i) / 8.0))
                    .all(|between| meeting.off(between) < TOGETHER * self.voxel())
    }

    /// Whether a chain starts and ends at the same corner and never leaves it. The mesh is a little
    /// ragged where several faces meet.
    pub(super) fn is_within_corner(&self, contact: &Contact, corners: &Corners) -> bool {
        let [Some(from), Some(to)] = contact.ends.map(|vertex| corners.at.get(&vertex)) else {
            return false;
        };
        let point = corners.points[*from];
        let around = self.around(&self.outline.junctions[&contact.ends[0]]);
        let meeting = Meeting::in_point(point, around.surfaces, self.voxel());
        from == to
            && (contact.path.points().iter()).all(|place| self.can_be_at(*place, point, &meeting))
    }
}
