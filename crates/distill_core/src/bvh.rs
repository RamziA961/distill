//! Bounding volume hierarchy over a triangle mesh, built on the CPU and traversed by
//! the GPU voxelizer.

use std::fmt;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use crate::geometry::{Aabb, Triangle};

/// [`GpuBvhNode::right`] value that marks a leaf.
pub const LEAF: u32 = u32::MAX;

/// A BVH node in the layout of `BvhNode` in `assets/shaders/common_types.wgsl`.
///
/// Internal nodes have `count == 0` and point at their two children. Leaves have
/// `count > 0`, `right == LEAF`, and `left` is the index of their first triangle in
/// [`Bvh::triangles`].
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct GpuBvhNode {
    min: [f32; 3],
    _pad0: u32,
    max: [f32; 3],
    _pad1: u32,
    pub left: u32,
    pub right: u32,
    pub count: u32,
    _pad2: u32,
}

impl GpuBvhNode {
    fn new(bounds: Aabb, left: u32, right: u32, count: u32) -> Self {
        Self {
            min: bounds.min.to_array(),
            _pad0: 0,
            max: bounds.max.to_array(),
            _pad1: 0,
            left,
            right,
            count,
            _pad2: 0,
        }
    }

    pub fn bounds(&self) -> Aabb {
        Aabb::new(Vec3::from(self.min), Vec3::from(self.max))
    }

    pub fn is_leaf(&self) -> bool {
        self.count > 0
    }
}

/// A triangle in the layout of `Triangle` in `assets/shaders/common_types.wgsl`:
/// three `vec3<f32>`, each padded to 16 bytes.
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

/// Why a [`Bvh`] could not be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BvhError {
    /// The mesh has no triangles.
    NoTriangles,
    /// A vertex of this triangle is NaN or infinite.
    NonFiniteVertex { triangle: usize },
}

impl fmt::Display for BvhError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoTriangles => write!(f, "the mesh has no triangles"),
            Self::NonFiniteVertex { triangle } => {
                write!(f, "triangle {triangle} has a NaN or infinite vertex")
            }
        }
    }
}

impl std::error::Error for BvhError {}

/// A BVH and the triangles it indexes, reordered so each leaf covers a contiguous range.
#[derive(Clone, Debug)]
pub struct Bvh {
    nodes: Vec<GpuBvhNode>,
    triangles: Vec<Triangle>,
}

impl Bvh {
    /// Builds a BVH by splitting each node at the median triangle centroid along the
    /// longest axis of the centroids' bounds, until a node holds at most `leaf_size`
    /// triangles. A `leaf_size` of 0 is treated as 1.
    pub fn build(triangles: &[Triangle], leaf_size: usize) -> Result<Self, BvhError> {
        if triangles.is_empty() {
            return Err(BvhError::NoTriangles);
        }
        if let Some(triangle) = triangles.iter().position(|t| !t.is_finite()) {
            return Err(BvhError::NonFiniteVertex { triangle });
        }

        let leaf_size = leaf_size.max(1);
        let centroids: Vec<Vec3> = triangles.iter().map(Triangle::centroid).collect();
        let mut order: Vec<u32> = (0..triangles.len() as u32).collect();
        let mut nodes = Vec::with_capacity(2 * triangles.len().div_ceil(leaf_size));

        let mut builder = Builder {
            triangles,
            centroids: &centroids,
            leaf_size,
            nodes: &mut nodes,
        };
        builder.node(&mut order, 0);

        let triangles = order.iter().map(|&i| triangles[i as usize]).collect();
        Ok(Self { nodes, triangles })
    }

    /// The nodes in depth-first order; the root is at index 0.
    pub fn nodes(&self) -> &[GpuBvhNode] {
        &self.nodes
    }

    /// The triangles in leaf order.
    pub fn triangles(&self) -> &[Triangle] {
        &self.triangles
    }

    /// The triangles in leaf order, in the GPU layout.
    pub fn gpu_triangles(&self) -> Vec<GpuTriangle> {
        self.triangles.iter().map(GpuTriangle::from).collect()
    }

    /// Bounds of the whole mesh.
    pub fn bounds(&self) -> Aabb {
        self.nodes[0].bounds()
    }

    /// Unsigned distance from `p` to the closest triangle.
    ///
    /// CPU reference for `closest_point_bvh` in `assets/shaders/voxelizer.compute.wgsl`.
    pub fn closest_distance(&self, p: Vec3) -> f32 {
        let mut best = f32::INFINITY;
        let mut stack = vec![0u32];

        while let Some(index) = stack.pop() {
            let node = &self.nodes[index as usize];
            if node.bounds().distance_to(p) > best {
                continue;
            }

            if node.is_leaf() {
                let first = node.left as usize;
                for triangle in &self.triangles[first..first + node.count as usize] {
                    best = best.min(triangle.distance_to(p));
                }
            } else {
                // Visit the nearer child first so `best` shrinks sooner.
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
}

struct Builder<'a> {
    triangles: &'a [Triangle],
    centroids: &'a [Vec3],
    leaf_size: usize,
    nodes: &'a mut Vec<GpuBvhNode>,
}

impl Builder<'_> {
    /// Builds the node for `order`, the triangle indices that start at position
    /// `first` in the final triangle order, and returns the node's index.
    fn node(&mut self, order: &mut [u32], first: usize) -> u32 {
        let bounds = order.iter().fold(Aabb::EMPTY, |b, &i| {
            b.union(self.triangles[i as usize].bounds())
        });

        let index = self.nodes.len();
        if order.len() <= self.leaf_size {
            self.nodes.push(GpuBvhNode::new(
                bounds,
                first as u32,
                LEAF,
                order.len() as u32,
            ));
            return index as u32;
        }
        // Reserve the slot so children land after their parent.
        self.nodes.push(GpuBvhNode::new(bounds, 0, 0, 0));

        let centroid_bounds = order
            .iter()
            .fold(Aabb::EMPTY, |b, &i| b.grow(self.centroids[i as usize]));
        let axis = longest_axis(centroid_bounds.extent());

        let mid = order.len() / 2;
        order.select_nth_unstable_by(mid, |&a, &b| {
            self.centroids[a as usize][axis].total_cmp(&self.centroids[b as usize][axis])
        });
        let (left_order, right_order) = order.split_at_mut(mid);

        let left = self.node(left_order, first);
        let right = self.node(right_order, first + mid);
        self.nodes[index] = GpuBvhNode::new(bounds, left, right, 0);
        index as u32
    }
}

fn longest_axis(extent: Vec3) -> usize {
    if extent.x >= extent.y && extent.x >= extent.z {
        0
    } else if extent.y >= extent.z {
        1
    } else {
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Small triangles in a row along +x, given out of order: triangle `k` of the
    /// input sits at x = (k * 37) % n. 37 is coprime with the counts used, so every
    /// slot is filled exactly once.
    fn shuffled_row(n: usize) -> Vec<Triangle> {
        (0..n)
            .map(|k| {
                let x = ((k * 37) % n) as f32;
                Triangle::new(
                    Vec3::new(x, 0.0, 0.0),
                    Vec3::new(x + 0.5, 0.0, 0.0),
                    Vec3::new(x, 0.5, 0.0),
                )
            })
            .collect()
    }

    /// A deterministic soup of triangles scattered in a 10-unit cube.
    fn scattered(n: usize) -> Vec<Triangle> {
        let mut state = 0x2545_f491_u32;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32 * 10.0
        };
        (0..n)
            .map(|_| {
                let a = Vec3::new(next(), next(), next());
                let b = a + Vec3::new(next(), next(), next()) * 0.1;
                let c = a + Vec3::new(next(), next(), next()) * 0.1;
                Triangle::new(a, b, c)
            })
            .collect()
    }

    fn leaves(bvh: &Bvh) -> impl Iterator<Item = &GpuBvhNode> {
        bvh.nodes().iter().filter(|n| n.is_leaf())
    }

    #[test]
    fn gpu_layouts_match_wgsl() {
        assert_eq!(size_of::<GpuBvhNode>(), 48);
        assert_eq!(size_of::<GpuTriangle>(), 48);
    }

    #[test]
    fn empty_mesh_is_an_error() {
        assert_eq!(Bvh::build(&[], 4).unwrap_err(), BvhError::NoTriangles);
    }

    #[test]
    fn non_finite_vertex_is_an_error() {
        let mut triangles = shuffled_row(8);
        triangles[5].b.y = f32::NAN;
        assert_eq!(
            Bvh::build(&triangles, 4).unwrap_err(),
            BvhError::NonFiniteVertex { triangle: 5 }
        );
    }

    #[test]
    fn single_triangle_is_one_leaf() {
        let triangles = shuffled_row(1);
        let bvh = Bvh::build(&triangles, 4).unwrap();
        assert_eq!(bvh.nodes().len(), 1);
        let root = bvh.nodes()[0];
        assert!(root.is_leaf());
        assert_eq!((root.left, root.right, root.count), (0, LEAF, 1));
    }

    #[test]
    fn leaves_partition_the_triangles() {
        let triangles = scattered(1000);
        let bvh = Bvh::build(&triangles, 4).unwrap();

        let mut ranges: Vec<(u32, u32)> = leaves(&bvh).map(|n| (n.left, n.count)).collect();
        ranges.sort();
        let mut next = 0;
        for (first, count) in ranges {
            assert_eq!(first, next, "leaf ranges must be contiguous and disjoint");
            assert!((1..=4).contains(&count));
            next += count;
        }
        assert_eq!(next as usize, triangles.len());

        // The output is a permutation of the input.
        let key = |t: &Triangle| t.centroid().to_array().map(f32::to_bits);
        let mut input: Vec<_> = triangles.iter().map(key).collect();
        let mut output: Vec<_> = bvh.triangles().iter().map(key).collect();
        input.sort();
        output.sort();
        assert_eq!(input, output);
    }

    #[test]
    fn node_bounds_contain_their_contents() {
        let bvh = Bvh::build(&scattered(500), 3).unwrap();
        for node in bvh.nodes() {
            let bounds = node.bounds();
            if node.is_leaf() {
                let first = node.left as usize;
                for t in &bvh.triangles()[first..first + node.count as usize] {
                    assert!(bounds.contains(&t.bounds()));
                }
            } else {
                assert!(bounds.contains(&bvh.nodes()[node.left as usize].bounds()));
                assert!(bounds.contains(&bvh.nodes()[node.right as usize].bounds()));
            }
        }
    }

    #[test]
    fn split_is_spatial_not_input_order() {
        // Input order is shuffled, so a split by input position would give children
        // that overlap along x. A spatial split gives disjoint halves.
        let bvh = Bvh::build(&shuffled_row(64), 4).unwrap();
        let root = bvh.nodes()[0];
        let left = bvh.nodes()[root.left as usize].bounds();
        let right = bvh.nodes()[root.right as usize].bounds();
        assert!(
            left.max.x < right.min.x,
            "children overlap: {left:?} {right:?}"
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
}
