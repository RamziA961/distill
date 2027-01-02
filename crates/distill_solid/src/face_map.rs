//! Where each face of a model is, for whoever draws the model or lets someone point at a face.

use glam::DVec3;

use crate::{
    net::Net,
    surface::{Cone, Cylinder, Sphere, Surface, Torus},
};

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
    pub shape: Shape,
    /// About how large it is, in square model units.
    pub area: f64,
}

/// What someone who makes the part would call a face, with the sizes that a drawing would give. Lengths
/// are in model units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Flat,
    /// The side of a round hole.
    Hole {
        radius: f64,
    },
    /// The side of something round, such as a post.
    Post {
        radius: f64,
    },
    /// A part of the side of a hole, such as a rounded inner corner or the end of a slot.
    InnerRound {
        radius: f64,
    },
    /// A part of the side of a post, such as a rounded edge.
    OuterRound {
        radius: f64,
    },
    /// The side of a cone. The `angle` is between its axis and its side, in radians.
    Cone {
        angle: f64,
    },
    /// A part of a ball.
    Ball {
        radius: f64,
    },
    /// A hollow in the shape of a part of a ball.
    BallPocket {
        radius: f64,
    },
    /// A part of a ring. The `radius` is that of its tube.
    Ring {
        radius: f64,
    },
}

impl Shape {
    /// What a face on `surface` is. `faces_out` says whether the surface's normal points out of the
    /// solid, and `facing` is how much the face faces in one direction, from 0 to 1.
    fn new(surface: Surface, faces_out: bool, facing: f64) -> Self {
        /// How much half the way around a cylinder faces in one direction. More of it does less.
        const HALF_AROUND: f64 = std::f64::consts::FRAC_2_PI;
        /// The end of a slot is exactly half, but the triangles at its sides can belong to the next
        /// face, or the other way round. So a hole has to be clearly more than half.
        const CLEARLY: f64 = 0.9;
        match surface {
            Surface::Plane(_) => Self::Flat,
            Surface::Cylinder(Cylinder { radius, .. }) => {
                match (facing < CLEARLY * HALF_AROUND, faces_out) {
                    (true, false) => Self::Hole { radius },
                    (true, true) => Self::Post { radius },
                    (false, false) => Self::InnerRound { radius },
                    (false, true) => Self::OuterRound { radius },
                }
            }
            Surface::Cone(Cone { angle, .. }) => Self::Cone { angle },
            Surface::Sphere(Sphere { radius, .. }) => match faces_out {
                true => Self::Ball { radius },
                false => Self::BallPocket { radius },
            },
            Surface::Torus(Torus { tube, .. }) => Self::Ring { radius: tube },
        }
    }
}

impl FaceMap {
    /// Describes each of `faces`, which are given by their surface and whether its normal points out of
    /// the solid.
    pub(crate) fn new(
        net: &Net,
        faces: impl Iterator<Item = (Surface, bool)>,
        of_triangles: Vec<Option<u32>>,
        edges: Vec<[DVec3; 2]>,
    ) -> Self {
        let faces: Vec<_> = faces.collect();
        // The sum of the directions in which the triangles of a face point, and that of their areas.
        let mut sums = vec![(DVec3::ZERO, 0.0); faces.len()];
        for (triangle, face) in net.mesh.iter_triangles().zip(&of_triangles) {
            if let Some(face) = face {
                let (direction, area) = &mut sums[*face as usize];
                let normal = triangle.area_normal().as_dvec3();
                *direction += normal;
                *area += normal.length();
            }
        }
        let faces = (faces.into_iter().zip(sums))
            .map(|((surface, faces_out), (direction, area))| MappedFace {
                shape: Shape::new(surface, faces_out, direction.length() / area),
                area,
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
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

    use glam::{Vec2, Vec3};

    use super::*;
    use crate::{
        build,
        formulas::{block, box_of, cone, faces, filleted_post, plain_block},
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

    /// The faces of a model that are not flat, which have to be the same before and after the solid is
    /// built.
    fn round_faces(distance: impl Fn(Vec3) -> f32 + Copy) -> Vec<MappedFace> {
        let found = faces(distance);
        let before = found.face_map();
        let solid = build(found).unwrap().face_map();
        let [before, solid] = [before, solid].map(|map| {
            assert!(map.of_triangles.iter().all(Option::is_some));
            let round = map
                .faces
                .into_iter()
                .filter(|face| face.shape != Shape::Flat);
            let mut round: Vec<_> = round.collect();
            // Building the solid can change their order.
            round.sort_by_key(|face| format!("{:?}", face.shape));
            round
        });
        let shapes = |faces: &[MappedFace]| faces.iter().map(|face| face.shape).collect::<Vec<_>>();
        assert_eq!(shapes(&before), shapes(&solid));
        solid
    }

    fn is_about(found: f64, expected: f64) -> bool {
        (found - expected).abs() < 0.03 * expected
    }

    #[test]
    fn a_hole_and_its_bevel_have_the_sizes_of_a_drawing() {
        let round = round_faces(block);
        assert_eq!(round.len(), 2);
        for face in round {
            match face.shape {
                Shape::Hole { radius } => {
                    assert!((radius - 6.0).abs() < 1e-3, "{radius}");
                    // The block is 16 high, and the bevel takes 1.5 of that.
                    assert!(is_about(face.area, TAU * 6.0 * 14.5), "{}", face.area);
                }
                Shape::Cone { angle } => assert!((angle - FRAC_PI_4).abs() < 1e-3, "{angle}"),
                shape => panic!("{shape:?}"),
            }
        }
    }

    #[test]
    fn posts_and_fillets_and_balls_are_told_apart() {
        let mut shapes: Vec<_> = (round_faces(filleted_post).iter())
            .map(|face| match face.shape {
                Shape::Post { radius } => ("post", radius),
                Shape::Ring { radius } => ("ring", radius),
                shape => panic!("{shape:?}"),
            })
            .collect();
        shapes.sort_by_key(|(name, _)| *name);
        let [("post", post), ("ring", ring)] = shapes[..] else {
            panic!("{shapes:?}");
        };
        assert!((post - 7.0).abs() < 1e-3 && (ring - 3.0).abs() < 1e-3);

        let ball = round_faces(|p| (p.length() - 8.0).max(p.y - 1.0));
        assert!(matches!(
            ball[..],
            [MappedFace {
                shape: Shape::Ball { .. },
                ..
            }]
        ));
        let pocket = round_faces(|p| plain_block(p).max(6.0 - (p - 8.0 * Vec3::Y).length()));
        assert!(matches!(
            pocket[..],
            [MappedFace {
                shape: Shape::BallPocket { .. },
                ..
            }]
        ));
    }

    #[test]
    fn rounded_edges_are_no_posts() {
        let edges = build(faces(|p| box_of(p, Vec3::new(16.0, 12.0, 14.0)) - 4.0));
        let map = edges.unwrap().face_map();
        let areas: Vec<f64> = (map.faces.iter())
            .filter(|face| matches!(face.shape, Shape::OuterRound { .. }))
            .map(|face| face.area)
            .collect();
        assert_eq!(areas.len(), 12);
        // Four edges along each axis, each a quarter of a circle with a radius of 4.
        let expected = 4.0 * FRAC_PI_2 * 4.0 * 2.0 * (16.0 + 12.0 + 14.0);
        let total = areas.iter().sum();
        assert!(is_about(total, expected), "{total}, not {expected}");
    }

    /// Which face the triangles at the sides of the ends belong to depends on where the slot is.
    #[test]
    fn the_ends_of_a_slot_are_no_holes() {
        for shift in 0..8 {
            let shift = 0.07 * shift as f32;
            let round = round_faces(|p| {
                let along = ((p.x - shift).abs() - 6.0).max(0.0);
                let slot = 5.0 - Vec2::new(along, p.z - shift).length();
                plain_block(p).max(slot)
            });
            assert_eq!(round.len(), 2);
            for face in round {
                let Shape::InnerRound { radius } = face.shape else {
                    panic!("{face:?} with a shift of {shift}");
                };
                assert!((radius - 5.0).abs() < 1e-3, "{radius}");
                assert!(is_about(face.area, PI * 5.0 * 16.0), "{}", face.area);
            }
        }
    }
}
