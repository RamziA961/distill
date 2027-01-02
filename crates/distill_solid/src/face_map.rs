//! Where each face of a model is, for whoever draws the model or lets someone point at a face.

use glam::DVec3;

use crate::{net::Net, surface::Surface};

/// The faces of a model on the mesh that they were found on.
/// [`Faces::face_map`](crate::Faces::face_map) and [`Solid::face_map`](crate::Solid::face_map) make it.
#[derive(Clone, Debug, Default)]
pub struct FaceMap {
    pub faces: Vec<MappedFace>,
    /// The face that each triangle belongs to, as its index in `faces`. It is `None` for a place without
    /// a face.
    pub of_triangles: Vec<Option<u32>>,
    /// Straight lines where one face ends and the next begins.
    pub edges: Vec<[DVec3; 2]>,
}

/// A face in a [`FaceMap`].
#[derive(Clone, Copy, Debug)]
pub struct MappedFace {
    pub surface: Surface,
    /// Whether the surface's [`normal`](Surface::normal) points out of the solid. For a hole it does not.
    pub faces_out: bool,
    /// About how large it is, in square model units.
    pub area: f64,
    /// Whether it goes more than half the way around, as the side of a hole does. A rounded edge does not.
    pub goes_around: bool,
}

impl FaceMap {
    /// Measures each of `faces`, which are given by their surface and whether that faces out.
    pub(crate) fn new(
        net: &Net,
        faces: impl Iterator<Item = (Surface, bool)>,
        of_triangles: Vec<Option<u32>>,
        edges: Vec<[DVec3; 2]>,
    ) -> Self {
        /// The length of the sum of all directions in which an arc of half a circle faces, as a part of
        /// what it is if all are the same. For more than half a circle it is less.
        const HALF_AROUND: f64 = std::f64::consts::FRAC_2_PI;
        /// An arc of exactly half a circle, such as the end of a slot, does not count as going around,
        /// also if the triangles at its ends belong to its neighbours or the other way round.
        const SURELY: f64 = 0.9;

        let faces: Vec<_> = faces.collect();
        let mut areas = vec![0.0; faces.len()];
        let mut facing = vec![DVec3::ZERO; faces.len()];
        for (triangle, face) in net.mesh.iter_triangles().zip(&of_triangles) {
            if let Some(face) = face {
                let normal = triangle.area_normal().as_dvec3();
                areas[*face as usize] += normal.length();
                facing[*face as usize] += normal;
            }
        }
        let faces = (faces.into_iter().zip(areas).zip(facing))
            .map(|(((surface, faces_out), area), facing)| MappedFace {
                surface,
                faces_out,
                area,
                goes_around: facing.length() < SURELY * HALF_AROUND * area,
            })
            .collect();
        Self {
            faces,
            of_triangles,
            edges,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    use glam::{Vec2, Vec3};

    use super::*;
    use crate::{
        build,
        formulas::{block, box_of, cone, faces},
    };

    /// How long the lines are together, and how far any of them is from the circle around the foot of
    /// the cone, which has a radius of 11.
    fn circle_of(edges: &[[DVec3; 2]]) -> [f64; 2] {
        let length = edges.iter().map(|[from, to]| from.distance(*to)).sum();
        let off = (edges.iter().flatten())
            .map(|at| {
                (at.with_y(0.0).length() - 11.0)
                    .abs()
                    .max((at.y + 10.0).abs())
            })
            .fold(0.0, f64::max);
        [length, off]
    }

    /// The cone has one edge, which is the circle around its foot. The mesh only has it roughly.
    #[test]
    fn the_lines_follow_the_edges() {
        let found = faces(cone);
        let voxel = found.net.voxel;
        let around = TAU * 11.0;
        let [length, off] = circle_of(&found.face_map().edges);
        assert!((length - around).abs() < 0.2 * around, "{length}");
        assert!(off < voxel, "{off}");

        let edges = build(found).unwrap().face_map().edges;
        let [length, off] = circle_of(&edges);
        assert!((length - around).abs() < 1e-2 * around, "{length}");
        assert!(off < 1e-3, "{off}");
        assert!((edges.iter()).all(|[from, to]| from.distance(*to) <= voxel));
    }

    /// The cylinders on `map`: their radius, whether they face out and go around, and their area.
    fn cylinders(map: &FaceMap) -> Vec<(f64, bool, bool, f64)> {
        (map.faces.iter())
            .filter_map(|face| match face.surface {
                Surface::Cylinder(cylinder) => {
                    Some((cylinder.radius, face.faces_out, face.goes_around, face.area))
                }
                _ => None,
            })
            .collect()
    }

    fn is_about(found: f64, expected: f64) -> bool {
        (found - expected).abs() < 0.03 * expected
    }

    /// Both stages give the same faces, and every triangle has one.
    #[test]
    fn a_hole_goes_around_and_faces_in() {
        let found = faces(block);
        let before = found.face_map();
        let solid = build(found).unwrap().face_map();
        for map in [before, solid] {
            let [(radius, faces_out, goes_around, area)] = cylinders(&map)[..] else {
                panic!("one hole");
            };
            assert!((radius - 6.0).abs() < 1e-3 && !faces_out && goes_around);
            // The block is 16 high, and the bevel takes 1.5 of that.
            assert!(is_about(area, TAU * 6.0 * 14.5), "{area}");
            assert!(map.of_triangles.iter().all(Option::is_some));
        }
    }

    #[test]
    fn rounded_edges_and_the_ends_of_a_slot_do_not_go_around() {
        let rounded = |p: Vec3| box_of(p, Vec3::new(16.0, 12.0, 14.0)) - 4.0;
        let edges = cylinders(&build(faces(rounded)).unwrap().face_map());
        assert_eq!(edges.len(), 12);
        assert!((edges.iter()).all(|(_, faces_out, goes_around, _)| *faces_out && !goes_around));
        let total: f64 = edges.iter().map(|(.., area)| area).sum();
        // Four edges along each axis, each a quarter of a circle with a radius of 4.
        let expected = 4.0 * FRAC_PI_2 * 4.0 * 2.0 * (16.0 + 12.0 + 14.0);
        assert!(is_about(total, expected), "{total}, not {expected}");

        let slotted = |p: Vec3| {
            let along = (p.x.abs() - 6.0).max(0.0);
            let slot = 5.0 - Vec2::new(along, p.z).length();
            box_of(p, Vec3::new(18.0, 8.0, 14.0)).max(slot)
        };
        let ends = cylinders(&build(faces(slotted)).unwrap().face_map());
        assert_eq!(ends.len(), 2);
        for (radius, faces_out, goes_around, area) in ends {
            assert!((radius - 5.0).abs() < 1e-3 && !faces_out && !goes_around);
            assert!(is_about(area, PI * 5.0 * 16.0), "{area}");
        }
    }
}
