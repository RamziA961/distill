//! Sorts a mesh's triangles into a tree of boxes, so that the nearest one to a point can be found
//! without looking at them all. It is built on the CPU, and the GPU uses it to turn the mesh into a
//! field.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use crate::{
    geometry::{Aabb, Triangle},
    parallel,
    tree::{GpuBvhNode, Tree},
};

/// A triangle, as the GPU reads it.
// This has the same layout as `Triangle` in distill_script's `common_types.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct GpuTriangle {
    a: [f32; 3],
    _pad0: u32,
    b: [f32; 3],
    _pad1: u32,
    c: [f32; 3],
    _pad2: u32,
}

impl From<&Triangle> for GpuTriangle {
    fn from(t: &Triangle) -> Self {
        Self {
            a: t.a.to_array(),
            _pad0: 0,
            b: t.b.to_array(),
            _pad1: 0,
            c: t.c.to_array(),
            _pad2: 0,
        }
    }
}

/// All the triangles in one box of a [`Bvh`], summed up as a single flat piece of surface.
///
/// [`Bvh::winding_number`] uses this for boxes that are far away, where the difference is too small
/// to matter. The piece is at the triangles' centre, and [`Self::area_normal`] is the sum of
/// theirs. None of them reaches further than `radius` from the centre.
// This has the same layout as `Dipole` in distill_script's `common_types.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct GpuDipole {
    center: [f32; 3],
    radius: f32,
    area_normal: [f32; 3],
    area: f32,
}

impl GpuDipole {
    /// The centre of the triangles, weighted by their areas.
    pub fn center(&self) -> Vec3 {
        Vec3::from(self.center)
    }

    /// How far the triangles reach from the centre.
    pub fn radius(&self) -> f32 {
        self.radius
    }

    /// The sum of the triangles' [`Triangle::area_normal`]s.
    pub fn area_normal(&self) -> Vec3 {
        Vec3::from(self.area_normal)
    }

    fn of_triangles(triangles: &[Triangle], bounds: Aabb) -> Self {
        let area: f32 = triangles.iter().map(|t| t.area_normal().length()).sum();
        let center = if area > 0.0 {
            triangles
                .iter()
                .map(|t| t.area_normal().length() * t.centroid())
                .sum::<Vec3>()
                / area
        } else {
            bounds.center()
        };
        let radius = triangles
            .iter()
            .flat_map(|t| [t.a, t.b, t.c])
            .map(|v| v.distance(center))
            .fold(0.0, f32::max);
        Self {
            center: center.to_array(),
            radius,
            area_normal: triangles
                .iter()
                .map(Triangle::area_normal)
                .sum::<Vec3>()
                .to_array(),
            area,
        }
    }

    fn merge(left: &Self, right: &Self, bounds: Aabb) -> Self {
        let area = left.area + right.area;
        let center = if area > 0.0 {
            (left.area * left.center() + right.area * right.center()) / area
        } else {
            bounds.center()
        };
        let radius = (left.center().distance(center) + left.radius)
            .max(right.center().distance(center) + right.radius);
        Self {
            center: center.to_array(),
            radius,
            area_normal: (left.area_normal() + right.area_normal()).to_array(),
            area,
        }
    }
}

/// How far a point must be from a node before [`Bvh::winding_number`] uses the node's dipole in
/// place of its triangles, in multiples of the dipole's radius. With dipoles alone (no
/// second-order terms), 2 keeps the error near 0.03 on a dense sphere, far below the 0.5 that
/// tells inside from outside. A value of 4 halves the error again, at three times the cost.
pub const WINDING_FAR_FIELD: f32 = 2.0;

/// Why a [`Bvh`] could not be built.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BvhError {
    #[error("the mesh has no triangles")]
    NoTriangles,
    #[error("triangle {triangle} has a NaN or infinite vertex")]
    NonFiniteVertex { triangle: usize },
}

/// A mesh whose triangles are sorted, so that questions about the nearest one are quick to answer.
///
/// To turn a mesh into a field, every voxel near the surface needs to know how far the mesh is and
/// whether it is inside. Looking at every triangle each time would take far too long. This is a
/// tree of boxes, a *bounding volume hierarchy*: each box holds some of the triangles, and is split
/// into two smaller ones. Whole boxes that are too far away can then be skipped.
///
/// `distill_gpu`'s `Voxelizer` copies this to the GPU and searches it there. The methods here do
/// the same on the CPU, for tests. The triangles are reordered, so that those in the same box are
/// next to each other.
#[derive(Clone, Debug)]
pub struct Bvh {
    nodes: Vec<GpuBvhNode>,
    /// One dipole per node, at the node's index.
    dipoles: Vec<GpuDipole>,
    triangles: Vec<Triangle>,
    /// See [`Self::boundary`].
    boundary: Vec<GpuBoundary>,
}

impl Bvh {
    /// Builds a BVH, in which the smallest boxes have at most `leaf_size` triangles. A `leaf_size`
    /// of 0 is treated as 1.
    pub fn build(triangles: &[Triangle], leaf_size: usize) -> Result<Self, BvhError> {
        if triangles.is_empty() {
            return Err(BvhError::NoTriangles);
        }
        if let Some(triangle) = triangles.iter().position(|t| !t.is_finite()) {
            return Err(BvhError::NonFiniteVertex { triangle });
        }

        // Finding the boundary means going over every edge, which takes about half as long as
        // the build, so the two run side by side.
        let ((tree, dipoles), unmatched) = parallel::both(
            || {
                let tree = Tree::around(triangles, leaf_size);
                let dipoles = dipoles(triangles, &tree);
                (tree, dipoles)
            },
            || unmatched_edges(triangles),
        );

        let Tree { nodes, order } = tree;
        let boundary = boundary(triangles, &order, unmatched);
        let triangles = order.iter().map(|&i| triangles[i as usize]).collect();
        Ok(Self {
            nodes,
            dipoles,
            triangles,
            boundary,
        })
    }

    /// The nodes in depth-first order; the root is at index 0.
    pub fn nodes(&self) -> &[GpuBvhNode] {
        &self.nodes
    }

    /// Each node's dipole, at the node's index.
    pub fn dipoles(&self) -> &[GpuDipole] {
        &self.dipoles
    }

    /// The triangles in leaf order.
    pub fn triangles(&self) -> &[Triangle] {
        &self.triangles
    }

    /// The triangles in leaf order, in the GPU layout.
    pub fn gpu_triangles(&self) -> Vec<GpuTriangle> {
        self.triangles.iter().map(GpuTriangle::from).collect()
    }

    /// The edges of the mesh's holes: those that no neighbouring triangle runs along in the
    /// opposite direction. A closed mesh has none.
    ///
    /// The GPU uses this to skip work. Far from any hole, [`Self::winding_number`] changes so
    /// slowly that it does not have to be computed for every point. How fast it can change is at
    /// most the sum of `length / (4π d²)` over the pieces, where `d` is the distance to each.
    ///
    /// The edges are grouped into a few hundred pieces at most, each of edges near each other. An
    /// edge counts once for each time it is left unmatched.
    pub fn boundary(&self) -> &[GpuBoundary] {
        &self.boundary
    }

    /// The total length of [`Self::boundary`].
    pub fn boundary_length(&self) -> f32 {
        self.boundary.iter().map(GpuBoundary::length).sum()
    }

    /// The bounds of the whole mesh.
    pub fn bounds(&self) -> Aabb {
        self.nodes[0].bounds()
    }

    /// How far `p` is from the nearest triangle. This does not say whether `p` is inside.
    ///
    /// The GPU does the same in `closest_distance` of distill_gpu's `voxelize.wesl`, and is tested
    /// against this.
    pub fn closest_distance(&self, p: Vec3) -> f32 {
        let mut best = f32::INFINITY;
        let mut stack = vec![0u32];

        while let Some(index) = stack.pop() {
            let node = &self.nodes[index as usize];
            if node.bounds().distance_to(p) > best {
                continue;
            }

            if node.is_leaf() {
                for triangle in &self.triangles[node.triangles()] {
                    best = best.min(triangle.distance_to(p));
                }
            } else {
                // Visit the nearer child first, so that `best` shrinks sooner.
                let left = self.nodes[node.left as usize].bounds().distance_to(p);
                let right = self.nodes[node.right as usize].bounds().distance_to(p);
                if left < right {
                    stack.extend([node.right, node.left]);
                } else {
                    stack.extend([node.left, node.right]);
                }
            }
        }

        best
    }

    /// Whether `p` is inside the mesh, as a number: about 1 inside and 0 outside. It is -1 inside a
    /// mesh whose triangles face inwards.
    ///
    /// It says how much of the view from `p` is filled by the mesh, seen from behind. This also
    /// works for a mesh with holes, where the number lies in between: count a point as inside if it
    /// is more than 0.5 from zero.
    ///
    /// Boxes further away than twice their radius are summed up by their [`GpuDipole`], so this
    /// stays quick for a mesh with many triangles. The method is from Barill et al., *Fast Winding
    /// Numbers for Soups and Clouds* (2018). The GPU does the same in `winding_number` of
    /// distill_gpu's `voxelize.wesl`, and is tested against this.
    pub fn winding_number(&self, p: Vec3) -> f32 {
        let mut solid_angle = 0.0;
        let mut stack = vec![0u32];

        while let Some(index) = stack.pop() {
            let node = &self.nodes[index as usize];
            let dipole = &self.dipoles[index as usize];
            let to_center = dipole.center() - p;
            let distance = to_center.length();
            if distance > WINDING_FAR_FIELD * dipole.radius() {
                solid_angle += to_center.dot(dipole.area_normal()) / distance.powi(3);
            } else if node.is_leaf() {
                for triangle in &self.triangles[node.triangles()] {
                    solid_angle += triangle.solid_angle(p);
                }
            } else {
                stack.extend([node.left, node.right]);
            }
        }

        solid_angle / (4.0 * std::f32::consts::PI)
    }
}

/// The dipole of each node of `tree`, which is around `triangles`.
fn dipoles(triangles: &[Triangle], tree: &Tree) -> Vec<GpuDipole> {
    let mut dipoles = vec![GpuDipole::zeroed(); tree.nodes.len()];
    // A node comes before the two in it, so this goes from the last one to the first.
    for (index, node) in tree.nodes.iter().enumerate().rev() {
        dipoles[index] = if node.is_leaf() {
            let order = tree.triangles_in(node).iter();
            let triangles: Vec<_> = order.map(|&i| triangles[i as usize]).collect();
            GpuDipole::of_triangles(&triangles, node.bounds())
        } else {
            let [left, right] = [node.left, node.right].map(|child| &dipoles[child as usize]);
            GpuDipole::merge(left, right, node.bounds())
        };
    }
    dipoles
}

/// The most pieces that [`Bvh::boundary`] is cut into. The limit keeps it cheap to bound how
/// fast the winding number changes, however ragged the mesh is.
pub const MOST_BOUNDARY_PIECES: usize = 256;

/// The fewest edges in a piece of [`Bvh::boundary`]. Only the last piece may have fewer.
const LEAST_PIECE_EDGES: usize = 16;

/// A part of the edge of a hole in a mesh, as the GPU reads it: a sphere around some of the edges,
/// and how long they are together. See [`Bvh::boundary`].
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct GpuBoundary {
    center: [f32; 3],
    radius: f32,
    length: f32,
    _pad: [f32; 3],
}

impl GpuBoundary {
    /// The centre of the sphere around the edges.
    pub fn center(&self) -> Vec3 {
        Vec3::from(self.center)
    }

    /// The radius of the sphere around the edges.
    pub fn radius(&self) -> f32 {
        self.radius
    }

    /// How long the edges are together.
    pub fn length(&self) -> f32 {
        self.length
    }

    /// The piece that holds `edges`. Each edge is given as its two ends and the number of times
    /// it counts.
    fn of_edges(edges: &[(Vec3, Vec3, f32)]) -> Self {
        let length = edges
            .iter()
            .map(|&(a, b, times)| times * a.distance(b))
            .sum();
        let ends = || edges.iter().flat_map(|&(a, b, _)| [a, b]);
        let center = ends().fold(Aabb::EMPTY, Aabb::grow).center();
        let radius = ends().map(|p| p.distance(center)).fold(0.0, f32::max);
        Self {
            center: center.to_array(),
            radius,
            length,
            _pad: [0.0; 3],
        }
    }
}

/// The two ends of side number `side` of `triangles`. Sides are numbered three to a triangle.
fn side(triangles: &[Triangle], side: u32) -> (Vec3, Vec3) {
    let t = &triangles[side as usize / 3];
    match side % 3 {
        0 => (t.a, t.b),
        1 => (t.b, t.c),
        _ => (t.c, t.a),
    }
}

/// The edges of `triangles` that no other triangle runs along in the opposite direction. Each is
/// given as the first side it was found on (see [`side`]) and how many times it is left
/// unmatched, with a sign for the direction.
///
/// Edges are matched by the exact positions of their ends, so a crack between faces whose
/// corners differ even slightly counts as boundary. 0 and -0 are the same position.
fn unmatched_edges(triangles: &[Triangle]) -> Vec<(u32, i32)> {
    type Edge = ([u32; 3], [u32; 3]);
    // Each edge has one entry, with its lesser end first. The count goes up for each side that
    // runs one way along the edge, and down for each that runs the other way.
    let mut net = rustc_hash::FxHashMap::<Edge, (u32, i32)>::default();
    net.reserve(triangles.len() * 3 / 2);
    for number in 0..triangles.len() as u32 * 3 {
        let (a, b) = side(triangles, number);
        let (a, b) = (
            a.to_array().map(|x| (x + 0.0).to_bits()),
            b.to_array().map(|x| (x + 0.0).to_bits()),
        );
        let (edge, way) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
        net.entry(edge).or_insert((number, 0)).1 += way;
    }
    net.into_values().filter(|&(_, times)| times != 0).collect()
}

/// Cuts the `unmatched` edges of `triangles` into the pieces of [`Bvh::boundary`]. The edges are
/// first sorted by the BVH's leaf `order`, so that those in a piece lie near each other.
fn boundary(triangles: &[Triangle], order: &[u32], unmatched: Vec<(u32, i32)>) -> Vec<GpuBoundary> {
    let mut leaf_position = vec![0u32; triangles.len()];
    for (position, &triangle) in order.iter().enumerate() {
        leaf_position[triangle as usize] = position as u32;
    }
    let mut unmatched = unmatched;
    unmatched.sort_unstable_by_key(|&(number, _)| (leaf_position[number as usize / 3], number % 3));
    let edges: Vec<_> = unmatched
        .into_iter()
        .map(|(number, times)| {
            let (a, b) = side(triangles, number);
            (a, b, times.unsigned_abs() as f32)
        })
        .collect();
    let size = edges
        .len()
        .div_ceil(MOST_BOUNDARY_PIECES)
        .max(LEAST_PIECE_EDGES);
    edges.chunks(size).map(GpuBoundary::of_edges).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::scattered;

    /// Small triangles in a row along +x, given out of order: triangle `k` of the input sits at
    /// x = (k * 37) % n. 37 is coprime with the counts used, so every slot is filled exactly
    /// once.
    /// The cube [-half, half]^3, wound outward.
    fn cube(half: f32) -> Vec<Triangle> {
        let corner = |i: u32| {
            half * Vec3::new(
                if i & 1 == 0 { -1.0 } else { 1.0 },
                if i & 2 == 0 { -1.0 } else { 1.0 },
                if i & 4 == 0 { -1.0 } else { 1.0 },
            )
        };
        let faces = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        faces
            .iter()
            .flat_map(|&[a, b, c, d]| {
                [
                    Triangle::new(corner(a), corner(b), corner(c)),
                    Triangle::new(corner(a), corner(c), corner(d)),
                ]
            })
            .collect()
    }

    /// A unit UV sphere wound outward, without the first `open_rings` rings around +y.
    fn sphere(segments: u32, rings: u32, open_rings: u32) -> Vec<Triangle> {
        use std::f32::consts::PI;
        let point = |ring: u32, segment: u32| {
            let theta = PI * ring as f32 / rings as f32;
            let phi = 2.0 * PI * segment as f32 / segments as f32;
            Vec3::new(
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            )
        };
        let mut triangles = Vec::new();
        for ring in open_rings..rings {
            for segment in 0..segments {
                let (a, b) = (point(ring, segment), point(ring, segment + 1));
                let (c, d) = (point(ring + 1, segment + 1), point(ring + 1, segment));
                if ring > 0 {
                    triangles.push(Triangle::new(a, b, d));
                }
                if ring < rings - 1 {
                    triangles.push(Triangle::new(b, c, d));
                }
            }
        }
        triangles
    }

    /// Points spread over the sphere of `radius` around the origin.
    fn shell(radius: f32, count: usize) -> impl Iterator<Item = Vec3> {
        // A Fibonacci lattice spreads the points evenly without randomness.
        let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
        (0..count).map(move |i| {
            let y = 1.0 - 2.0 * (i as f32 + 0.5) / count as f32;
            let r = (1.0 - y * y).sqrt();
            let phi = golden * i as f32;
            radius * Vec3::new(r * phi.cos(), y, r * phi.sin())
        })
    }

    fn exact_winding_number(triangles: &[Triangle], p: Vec3) -> f32 {
        triangles.iter().map(|t| t.solid_angle(p)).sum::<f32>() / (4.0 * std::f32::consts::PI)
    }

    #[test]
    fn gpu_layouts_match_wgsl() {
        assert_eq!(size_of::<GpuBvhNode>(), 48);
        assert_eq!(size_of::<GpuTriangle>(), 48);
        assert_eq!(size_of::<GpuDipole>(), 32);
    }

    #[test]
    fn empty_mesh_is_an_error() {
        assert_eq!(Bvh::build(&[], 4).unwrap_err(), BvhError::NoTriangles);
    }

    #[test]
    fn non_finite_vertex_is_an_error() {
        let mut triangles = scattered(8);
        triangles[5].b.y = f32::NAN;
        assert_eq!(
            Bvh::build(&triangles, 4).unwrap_err(),
            BvhError::NonFiniteVertex { triangle: 5 }
        );
    }

    #[test]
    fn closest_distance_matches_brute_force() {
        let triangles = scattered(300);
        let bvh = Bvh::build(&triangles, 4).unwrap();

        for i in 0..6 {
            for j in 0..6 {
                for k in 0..6 {
                    let p = Vec3::new(i as f32, j as f32, k as f32) * 2.4 - Vec3::ONE;
                    let brute = triangles
                        .iter()
                        .map(|t| t.distance_to(p))
                        .fold(f32::INFINITY, f32::min);
                    let fast = bvh.closest_distance(p);
                    assert!(
                        (brute - fast).abs() < 1e-5,
                        "at {p}: brute force {brute}, bvh {fast}"
                    );
                }
            }
        }
    }

    #[test]
    fn winding_number_is_one_inside_and_zero_outside_at_any_scale() {
        for scale in [1e-3, 1.0, 1e3] {
            let bvh = Bvh::build(&cube(scale), 4).unwrap();
            for p in shell(0.8 * scale, 200) {
                let w = bvh.winding_number(p);
                assert!((w - 1.0).abs() < 1e-3, "scale {scale}: w = {w} at {p}");
            }
            for p in shell(2.0 * scale, 200) {
                let w = bvh.winding_number(p);
                assert!(w.abs() < 1e-3, "scale {scale}: w = {w} at {p}");
            }
        }
    }

    #[test]
    fn inward_winding_gives_minus_one_inside() {
        let inverted: Vec<Triangle> = cube(1.0)
            .iter()
            .map(|t| Triangle::new(t.a, t.c, t.b))
            .collect();
        let bvh = Bvh::build(&inverted, 4).unwrap();
        assert!((bvh.winding_number(Vec3::splat(0.1)) + 1.0).abs() < 1e-3);
    }

    #[test]
    fn dipoles_match_the_exact_sum() {
        let triangles = sphere(64, 32, 0);
        let bvh = Bvh::build(&triangles, 4).unwrap();
        let mut worst: f32 = 0.0;
        for radius in [0.5, 0.9, 0.99, 1.01, 1.1, 2.0, 10.0] {
            for p in shell(radius, 100) {
                let error = (bvh.winding_number(p) - exact_winding_number(&triangles, p)).abs();
                worst = worst.max(error);
            }
        }
        // Only the sign is used, decided at 0.5, so an error of this size changes no voxel.
        assert!(worst < 0.05, "worst error {worst}");
    }

    #[test]
    fn a_hole_does_not_turn_the_mesh_inside_out() {
        // A sphere without its cap, which covers 2 of its 32 rings: this leaves a hole about 0.4
        // across. Counting ray crossings would fail for every ray through the hole.
        let bvh = Bvh::build(&sphere(64, 32, 2), 4).unwrap();
        for p in shell(0.8, 500) {
            let w = bvh.winding_number(p);
            assert!(w > 0.5, "w = {w} inside at {p}");
        }
        for p in shell(1.2, 500) {
            let w = bvh.winding_number(p);
            assert!(w.abs() < 0.5, "w = {w} outside at {p}");
        }
    }

    #[test]
    fn dipoles_cover_their_triangles() {
        let bvh = Bvh::build(&scattered(1000), 4).unwrap();
        for (node, dipole) in bvh.nodes().iter().zip(bvh.dipoles()) {
            if node.is_leaf() {
                let first = node.left as usize;
                for t in &bvh.triangles()[first..first + node.count as usize] {
                    for v in [t.a, t.b, t.c] {
                        assert!(v.distance(dipole.center()) <= dipole.radius() * (1.0 + 1e-5));
                    }
                }
            } else {
                // A parent's sphere contains its children's spheres.
                for child in [node.left, node.right] {
                    let c = &bvh.dipoles()[child as usize];
                    assert!(
                        c.center().distance(dipole.center()) + c.radius()
                            <= dipole.radius() * (1.0 + 1e-5)
                    );
                }
            }
        }
        let total: Vec3 = bvh.triangles().iter().map(Triangle::area_normal).sum();
        assert!((bvh.dipoles()[0].area_normal() - total).length() <= 1e-4 * total.length());
    }

    #[test]
    fn only_an_open_mesh_has_a_boundary() {
        let closed = Bvh::build(&cube(0.5), 4).unwrap();
        assert!(closed.boundary().is_empty());
        // Without its first face, the cube is open along the four sides of that square.
        let open = Bvh::build(&cube(0.5)[2..], 4).unwrap();
        assert!(
            (open.boundary_length() - 4.0).abs() < 1e-5,
            "{}",
            open.boundary_length()
        );
        // The boundary's only piece holds the square's sides, so its radius reaches the square's
        // corners.
        let [piece] = open.boundary() else {
            panic!("{:?}", open.boundary())
        };
        assert!((piece.radius() - 0.5f32.sqrt()).abs() < 1e-5, "{piece:?}");
        // A face wound the wrong way runs along its sides in the same direction as its
        // neighbours do, so each side is left unmatched twice.
        let mut flipped = cube(0.5);
        for t in &mut flipped[..2] {
            std::mem::swap(&mut t.b, &mut t.c);
        }
        let flipped = Bvh::build(&flipped, 4).unwrap();
        assert!((flipped.boundary_length() - 8.0).abs() < 1e-5);
    }
}
