//! How two faces meet along a chain of the outline.

use glam::DVec3;

use super::{Around, curve::simple, meet::Meeting, outline::Chain};
use crate::{path::Path, solid::Curve};

/// What is known about a chain before its corners are.
pub(super) struct Contact {
    /// The vertices of the mesh where it starts and ends.
    pub ends: [u32; 2],
    /// Where the mesh has it.
    pub path: Path,
    /// The surfaces beside it.
    pub meeting: Meeting,
    /// How far its curve can be from where they meet.
    pub exact: f64,
    /// How far it can be from any of them.
    pub allowed: f64,
    /// The line or circle along which the two faces touch, if they do.
    pub seam: Option<Curve>,
}

impl Contact {
    /// `places` are where the vertices of the `chain` are, and `around` has the surfaces beside it.
    pub fn new(chain: &Chain, places: Vec<DVec3>, around: Around, voxel: f64) -> Self {
        let mut contact = Self {
            ends: chain.ends(),
            meeting: Meeting::along(&places, around.surfaces, voxel),
            path: Path::through(places),
            exact: around.exact,
            allowed: around.allowed,
            seam: None,
        };
        contact.seam = contact.find_seam();
        contact
    }

    /// Finds the seam from the middle of the chain. Near the ends, other faces may touch these two.
    fn find_seam(&self) -> Option<Curve> {
        let goes_around = self.ends[0] == self.ends[1];
        if goes_around || !self.meeting.is_smooth() {
            return None;
        }
        let points: Vec<DVec3> = (2..=8)
            .map(|i| self.meeting.near(self.path.at(0.1 * f64::from(i))))
            .collect();
        simple(&points, self.exact)
    }
}
