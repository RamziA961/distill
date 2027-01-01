//! Follows the borders between faces over the mesh. This only says what is next to what, and roughly
//! where. The exact places come later, from the surfaces.

use std::collections::BTreeMap;

use glam::DVec3;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    net::Net,
    recognise::Faces,
    solid::{Border, Stretch},
    surface::{Plane, Surface},
};

/// A connected part of the mesh that becomes one face of the solid.
pub(super) struct Part {
    /// Its index in [`Faces::list`].
    pub face: usize,
    /// A whole ball or ring has no border. It is cut in two along this plane, so that it has one.
    pub cut: Option<Plane>,
    /// The way around each of its borders, with the part on the left as seen from outside. The
    /// edges are still chains here.
    pub borders: Vec<Border>,
}

/// A piece of border between two parts, from one junction to the next.
pub(super) struct Chain {
    /// The part to its left and the one to its right.
    pub between: [usize; 2],
    /// The vertices of the mesh along it. If it goes around and never meets a junction, the last is
    /// the same as the first.
    pub vertices: Vec<u32>,
}

impl Chain {
    /// The first and the last vertex.
    pub fn ends(&self) -> [u32; 2] {
        [self.vertices[0], self.vertices[self.vertices.len() - 1]]
    }
}

/// Everything about the borders.
pub(super) struct Outline {
    pub parts: Vec<Part>,
    pub chains: Vec<Chain>,
    /// The vertices where three or more borders meet, or where two cross, with the parts around
    /// each.
    pub junctions: BTreeMap<u32, Vec<usize>>,
    /// The part that each triangle belongs to.
    pub of: Vec<usize>,
}

/// How far around a point where edges cross the mesh may be wrong about what is next to what, in
/// voxels. It has no vertex there, so one pair of faces is connected where all four only meet in a
/// point.
pub(super) const AROUND_CROSSING: f64 = 2.0;

/// One side of a triangle: the triangle, and the corner that it starts at.
type Side = (u32, usize);

impl Outline {
    /// Follows the borders of `faces`. `crossings` are points where two edges cross.
    pub fn follow(faces: &Faces, crossings: &[DVec3]) -> Self {
        let net = &faces.net;
        let reach = AROUND_CROSSING * net.voxel;
        let is_near = |vertex: &u32| {
            let place = net.place(*vertex);
            crossings.iter().any(|at| place.distance(*at) < reach)
        };
        let is_unsure: Vec<bool> = (net.mesh.triangles.iter())
            .map(|corners| corners.iter().any(is_near))
            .collect();
        let (mut parts, of) = parts(faces, &is_unsure);
        let walk = Walk { net, of: &of };
        let mut junctions = walk.junctions();
        for crossing in crossings {
            walk.add_crossing(*crossing, reach, &mut junctions);
        }
        let mut chains: Vec<Chain> = Vec::new();
        // The chain that starts with each side, and the direction in which it is followed.
        let mut known: FxHashMap<Side, Stretch> = FxHashMap::default();
        let mut seen: FxHashSet<Side> = FxHashSet::default();
        for side in walk.borders() {
            if seen.contains(&side) {
                continue;
            }
            let mut ring = Vec::new();
            let mut at = side;
            while seen.insert(at) {
                ring.push(at);
                at = walk.next_along_border(at);
            }
            let is_junction = |side: &Side| junctions.contains_key(&walk.start(*side));
            // Without a junction, both sides of the border have to start at the same vertex.
            let first = (0..ring.len())
                .min_by_key(|i| (!is_junction(&ring[*i]), walk.start(ring[*i])))
                .expect("a ring has sides");
            ring.rotate_left(first);
            let mut border = Vec::new();
            for piece in ring.chunk_by(|_, next| !is_junction(next)) {
                let chain = known.get(&piece[0]).copied().unwrap_or_else(|| {
                    let number = chains.len();
                    let last = piece[piece.len() - 1];
                    // The part on the other side comes along the same chain the other way.
                    let back = Stretch {
                        edge: number,
                        forwards: false,
                    };
                    known.insert(walk.across(last), back);
                    chains.push(walk.chain(piece));
                    Stretch {
                        edge: number,
                        forwards: true,
                    }
                });
                border.push(chain);
            }
            parts[of[side.0 as usize]].borders.push(border);
        }
        Self {
            parts,
            chains,
            junctions,
            of,
        }
    }
}

/// The parts of the mesh, and the part of each triangle. Parts are not connected through triangles
/// that are unsure. Those go to the nearest part of the same face.
fn parts(faces: &Faces, is_unsure: &[bool]) -> (Vec<Part>, Vec<usize>) {
    let net = &faces.net;
    let face_of = |triangle: u32| faces.of_triangles()[triangle as usize];
    let mut of: Vec<Option<usize>> = vec![None; net.len()];
    let mut parts: Vec<Part> = Vec::new();
    let mut add = |groups: Vec<Vec<u32>>, of: &mut [Option<usize>]| {
        for group in groups {
            for triangle in &group {
                of[*triangle as usize] = Some(parts.len());
            }
            parts.push(Part {
                face: face_of(group[0]).expect("every place is recognised") as usize,
                cut: None,
                borders: Vec::new(),
            });
        }
    };
    let is_sure = |triangle: &u32| !is_unsure[*triangle as usize];
    add(
        net.groups(|triangle| Some(triangle).filter(is_sure).and_then(face_of)),
        &mut of,
    );
    hand_out(faces, &mut of);
    // A face can be so small that all of it is unsure.
    let left = net.groups(|triangle| face_of(triangle).filter(|_| of[triangle as usize].is_none()));
    add(left, &mut of);
    let mut of: Vec<usize> = (of.into_iter())
        .map(|part| part.expect("every triangle is in a group"))
        .collect();
    cut_whole_ones(faces, &mut parts, &mut of);
    (parts, of)
}

/// Gives each triangle without a part to the part of its face that is the fewest triangles away.
fn hand_out(faces: &Faces, of: &mut [Option<usize>]) {
    let mut left: Vec<usize> = (0..of.len()).filter(|i| of[*i].is_none()).collect();
    loop {
        let found: Vec<(usize, usize)> = (left.iter())
            .filter_map(|triangle| {
                let face = faces.of_triangles()[*triangle];
                let mut beside = faces.net.next_to(*triangle as u32).map(|i| i as usize);
                let part = beside
                    .find_map(|other| of[other].filter(|_| faces.of_triangles()[other] == face));
                Some((*triangle, part?))
            })
            .collect();
        if found.is_empty() {
            return;
        }
        for (triangle, part) in found {
            of[triangle] = Some(part);
        }
        left.retain(|triangle| of[*triangle].is_none());
    }
}

/// Cuts each part without a border in two halves.
fn cut_whole_ones(faces: &Faces, parts: &mut Vec<Part>, of: &mut [usize]) {
    let mut has_border = vec![false; parts.len()];
    for (triangle, part) in of.iter().enumerate() {
        let mut beside = faces.net.next_to(triangle as u32);
        has_border[*part] |= beside.any(|other| of[other as usize] != *part);
    }
    for whole in (0..has_border.len()).filter(|part| !has_border[*part]) {
        let face = parts[whole].face;
        let Some(plane) = middle_plane(&faces.list()[face].surface) else {
            continue;
        };
        parts[whole].cut = Some(plane);
        for (triangle, part) in of.iter_mut().enumerate() {
            let middle = faces.net.middle(triangle);
            if *part == whole && Surface::Plane(plane).distance(middle) > 0.0 {
                *part = parts.len();
            }
        }
        parts.push(Part {
            face,
            cut: Some(plane),
            borders: Vec::new(),
        });
    }
}

/// A plane that cuts a whole ball or ring in two halves that are alike.
fn middle_plane(surface: &Surface) -> Option<Plane> {
    let (normal, point) = match surface {
        Surface::Sphere(sphere) => (DVec3::Z, sphere.center),
        Surface::Torus(torus) => (torus.axis.direction, torus.axis.point),
        // The others go on for ever, so they always have a border.
        Surface::Plane(_) | Surface::Cylinder(_) | Surface::Cone(_) => return None,
    };
    Some(Plane {
        normal,
        offset: normal.dot(point),
    })
}

/// Walks from triangle to triangle.
struct Walk<'a> {
    net: &'a Net,
    /// The part of each triangle.
    of: &'a [usize],
}

impl Walk<'_> {
    /// The vertex that a side starts at.
    fn start(&self, (triangle, corner): Side) -> u32 {
        self.net.mesh.triangles[triangle as usize][corner % 3]
    }

    /// The vertex that a side ends at.
    fn end(&self, (triangle, corner): Side) -> u32 {
        self.start((triangle, corner + 1))
    }

    fn part(&self, side: Side) -> usize {
        self.of[side.0 as usize]
    }

    /// The same side as seen from the triangle on its other side.
    fn across(&self, side: Side) -> Side {
        let other = self.net.beside[side.0 as usize][side.1].expect("the mesh is closed");
        let corner = (0..3)
            .find(|corner| self.start((other, *corner)) == self.end(side))
            .expect("neighbours share two corners");
        (other, corner)
    }

    fn is_border(&self, side: Side) -> bool {
        self.part(self.across(side)) != self.part(side)
    }

    /// Every side at the border of a part.
    fn borders(&self) -> impl Iterator<Item = Side> {
        (0..self.of.len() as u32)
            .flat_map(|triangle| (0..3).map(move |corner| (triangle, corner)))
            .filter(|side| self.is_border(*side))
    }

    /// The side at which the border of the same part goes on.
    fn next_along_border(&self, (triangle, corner): Side) -> Side {
        let mut side = (triangle, (corner + 1) % 3);
        while !self.is_border(side) {
            let (triangle, corner) = self.across(side);
            side = (triangle, (corner + 1) % 3);
        }
        side
    }

    fn junctions(&self) -> BTreeMap<u32, Vec<usize>> {
        let mut leaving: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        for side in self.borders() {
            leaving
                .entry(self.start(side))
                .or_default()
                .push(self.part(side));
        }
        leaving.retain(|_, parts| parts.len() > 2);
        leaving
    }

    /// Makes the vertex of each border that is nearest to a crossing a junction, unless the border
    /// has one close to it already.
    fn add_crossing(&self, at: DVec3, reach: f64, junctions: &mut BTreeMap<u32, Vec<usize>>) {
        let off = |vertex: u32| self.net.place(vertex).distance(at);
        let mut nearest: BTreeMap<[usize; 2], u32> = BTreeMap::new();
        for side in self.borders() {
            let (one, other) = (self.part(side), self.part(self.across(side)));
            let vertex = self.start(side);
            if one < other && off(vertex) < reach {
                let known = nearest.entry([one, other]).or_insert(vertex);
                if off(vertex) < off(*known) {
                    *known = vertex;
                }
            }
        }
        for (pair, vertex) in nearest {
            let has_one = (junctions.iter()).any(|(junction, parts)| {
                off(*junction) < 2.0 * reach && pair.iter().all(|part| parts.contains(part))
            });
            if !has_one {
                junctions.insert(vertex, pair.to_vec());
            }
        }
    }

    fn chain(&self, sides: &[Side]) -> Chain {
        let first = sides[0];
        let mut vertices: Vec<u32> = sides.iter().map(|side| self.start(*side)).collect();
        vertices.push(self.end(sides[sides.len() - 1]));
        Chain {
            between: [self.part(first), self.part(self.across(first))],
            vertices,
        }
    }
}
