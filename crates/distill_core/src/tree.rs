//! Sorts triangles into a tree of boxes, so that a search can skip whole boxes instead of looking at
//! every triangle.
//!
//! [`Bvh`](crate::Bvh) uses it to find how far a mesh is, and [`MeshCheck`](crate::MeshCheck) to find
//! triangles that cut through each other.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use crate::geometry::{Aabb, Triangle};

/// The value of [`GpuBvhNode::right`] that marks a leaf.
pub(crate) const LEAF: u32 = u32::MAX;

/// One box of a tree of them, such as a [`Bvh`](crate::Bvh), as the GPU reads it.
///
/// A box either has two smaller boxes in it, or it is a leaf, which has triangles. In a leaf,
/// `count` is how many there are, and `left` is the index of the first in [`Bvh::triangles`](crate::Bvh::triangles). In
/// the others, `count` is 0, and `left` and `right` are the indices of the smaller boxes.
// This has the same layout as `BvhNode` in distill_script's `common_types.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct GpuBvhNode {
    min: [f32; 3],
    _pad0: u32,
    max: [f32; 3],
    _pad1: u32,
    /// In a leaf, the index of its first triangle. Otherwise, the index of a smaller box.
    pub left: u32,
    /// The index of the other smaller box, if this is not a leaf.
    pub right: u32,
    /// How many triangles are in the leaf, or 0 if this is not one.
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

    /// The box itself.
    pub fn bounds(&self) -> Aabb {
        Aabb::new(Vec3::from(self.min), Vec3::from(self.max))
    }

    /// Whether the box has triangles in it, and not two smaller boxes.
    pub fn is_leaf(&self) -> bool {
        self.count > 0
    }

    /// Where the triangles of a leaf are, in the order of the tree.
    pub(crate) fn triangles(&self) -> Range<usize> {
        let first = self.left as usize;
        first..first + self.count as usize
    }
}

/// A tree of boxes around triangles. Each box is split into two smaller ones, until only a few
/// triangles are left in it.
pub(crate) struct Tree {
    /// The boxes. The first one is around everything, and each comes before those in it.
    pub nodes: Vec<GpuBvhNode>,
    /// The positions of the triangles, with those in the same box next to each other.
    pub order: Vec<u32>,
}

impl Tree {
    /// The tree around `triangles`, which cannot be empty. Each box is split at the median of the
    /// triangles' centroids, along the longest axis of the centroids' bounds, until it has at most
    /// `leaf_size` triangles. A `leaf_size` of 0 is treated as 1.
    pub fn around(triangles: &[Triangle], leaf_size: usize) -> Self {
        let leaf_size = leaf_size.max(1);
        let centroids: Vec<Vec3> = triangles.iter().map(Triangle::centroid).collect();
        let mut order: Vec<u32> = (0..triangles.len() as u32).collect();
        let mut builder = Builder {
            triangles,
            centroids: &centroids,
            leaf_size,
            nodes: Vec::with_capacity(2 * triangles.len().div_ceil(leaf_size)),
        };
        builder.node(&mut order, 0);
        Self {
            nodes: builder.nodes,
            order,
        }
    }

    /// The positions of the triangles in `leaf`.
    pub fn triangles_in(&self, leaf: &GpuBvhNode) -> &[u32] {
        &self.order[leaf.triangles()]
    }
}

struct Builder<'a> {
    triangles: &'a [Triangle],
    centroids: &'a [Vec3],
    leaf_size: usize,
    nodes: Vec<GpuBvhNode>,
}

impl Builder<'_> {
    /// Builds the node for `order` and returns the node's index. `order` holds the indices of
    /// the node's triangles, which start at position `first` in the final triangle order.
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
        // Reserve this node's slot first, so that its children come after it.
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
    use crate::random::scattered;

    #[test]
    fn single_triangle_is_one_leaf() {
        let tree = Tree::around(&scattered(1), 4);
        assert_eq!(tree.nodes.len(), 1);
        let root = tree.nodes[0];
        assert!(root.is_leaf());
        assert_eq!((root.left, root.right, root.count), (0, LEAF, 1));
    }

    #[test]
    fn every_triangle_is_in_one_leaf() {
        let tree = Tree::around(&scattered(1000), 4);
        let leaves = tree.nodes.iter().filter(|node| node.is_leaf());
        let mut ranges: Vec<_> = leaves.map(GpuBvhNode::triangles).collect();
        ranges.sort_by_key(|range| range.start);
        let mut next = 0;
        for range in ranges {
            assert_eq!(range.start, next, "leaves must be contiguous and disjoint");
            assert!((1..=4).contains(&range.len()));
            next = range.end;
        }
        assert_eq!(next, 1000);

        let mut order = tree.order;
        order.sort_unstable();
        assert!(order.into_iter().eq(0..1000));
    }

    #[test]
    fn node_bounds_contain_their_contents() {
        let triangles = scattered(500);
        let tree = Tree::around(&triangles, 3);
        for node in &tree.nodes {
            let bounds = node.bounds();
            if node.is_leaf() {
                for &triangle in tree.triangles_in(node) {
                    assert!(bounds.contains(&triangles[triangle as usize].bounds()));
                }
            } else {
                assert!(bounds.contains(&tree.nodes[node.left as usize].bounds()));
                assert!(bounds.contains(&tree.nodes[node.right as usize].bounds()));
            }
        }
    }

    /// Splitting by position in the list would give halves that overlap along x, as the row is
    /// shuffled. Splitting by position in space does not.
    #[test]
    fn split_is_spatial_not_input_order() {
        let row: Vec<_> = (0..64)
            .map(|k| {
                let corner = Vec3::new(((k * 37) % 64) as f32, 0.0, 0.0);
                Triangle::new(corner, corner + 0.5 * Vec3::X, corner + 0.5 * Vec3::Y)
            })
            .collect();
        let tree = Tree::around(&row, 4);
        let [left, right] = [tree.nodes[0].left, tree.nodes[0].right]
            .map(|child| tree.nodes[child as usize].bounds());
        assert!(
            left.max.x < right.min.x,
            "children overlap: {left:?} {right:?}"
        );
    }
}
