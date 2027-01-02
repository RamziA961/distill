//! Sorts triangles into a tree of boxes, so that a search can skip whole boxes instead of looking at
//! every triangle.
//!
//! [`Bvh`](crate::Bvh) uses it to find how far a mesh is, [`MeshCheck`](crate::MeshCheck) to find
//! triangles that cut through each other, and [`Raycaster`](crate::Raycaster) to find what a ray meets.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use crate::{
    geometry::{Aabb, Triangle},
    parallel,
};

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
        let builder = Builder::new(triangles, leaf_size);
        let (mut order, mut nodes) = builder.start();
        builder.add(&mut order, 0, 0, &mut nodes);
        Self::new(nodes, order)
    }

    /// The same as [`Self::around`], which pauses if there is only one thread, so that a browser's
    /// page can draw.
    pub async fn around_with_pauses(triangles: &[Triangle], leaf_size: usize) -> Self {
        if parallel::threads() > 1 {
            return Self::around(triangles, leaf_size);
        }
        let builder = Builder::new(triangles, leaf_size);
        let (mut order, mut nodes) = builder.start();
        builder.add_with_pauses(&mut order, 0, &mut nodes).await;
        Self::new(nodes, order)
    }

    fn new(nodes: Vec<GpuBvhNode>, order: Vec<Placed>) -> Self {
        Self {
            nodes,
            order: order.into_iter().map(|(_, triangle)| triangle).collect(),
        }
    }

    /// The positions of the triangles in `leaf`.
    pub fn triangles_in(&self, leaf: &GpuBvhNode) -> &[u32] {
        &self.order[leaf.triangles()]
    }
}

/// The fewest triangles that are worth starting a thread for, or pausing after.
const LEAST_SHARE: usize = 1 << 13;

/// The centroid of a triangle, and its position in the list.
type Placed = (Vec3, u32);

struct Builder<'a> {
    triangles: &'a [Triangle],
    leaf_size: usize,
    /// How many triangles one thread should have. The halves of a box with more are built at the same
    /// time.
    share: usize,
}

impl<'a> Builder<'a> {
    fn new(triangles: &'a [Triangle], leaf_size: usize) -> Self {
        let share = triangles.len().div_ceil(parallel::threads() as usize);
        Self {
            triangles,
            leaf_size: leaf_size.max(1),
            share: share.max(LEAST_SHARE),
        }
    }

    /// The triangles, in no order yet, and room for the nodes.
    fn start(&self) -> (Vec<Placed>, Vec<GpuBvhNode>) {
        let centroids = self.triangles.iter().map(Triangle::centroid);
        let nodes = Vec::with_capacity(self.nodes_around(self.triangles.len()));
        (centroids.zip(0..).collect(), nodes)
    }

    /// Adds the node for `order` and all those in it to `nodes`, and returns its index and its box.
    /// `order` has the node's triangles, which start at position `first` in the final order.
    /// `before` is how many nodes of the tree come before those in `nodes`.
    fn add(
        &self,
        order: &mut [Placed],
        first: usize,
        before: usize,
        nodes: &mut Vec<GpuBvhNode>,
    ) -> (u32, Aabb) {
        let own = nodes.len();
        if order.len() <= self.leaf_size {
            let bounds = (order.iter())
                .map(|(_, triangle)| self.triangles[*triangle as usize].bounds())
                .fold(Aabb::EMPTY, Aabb::union);
            let count = order.len() as u32;
            nodes.push(GpuBvhNode::new(bounds, first as u32, LEAF, count));
            return ((before + own) as u32, bounds);
        }
        let is_shared = order.len() > self.share;
        // This node's place comes before those of its children.
        nodes.push(GpuBvhNode::new(Aabb::EMPTY, 0, 0, 0));
        let (left, right) = split(order);
        let mid = first + left.len();
        let (left, right) = if is_shared {
            let before_right = before + nodes.len() + self.nodes_around(left.len());
            let (left, (right, mut on_right)) = parallel::both(
                || self.add(left, first, before, nodes),
                || {
                    let mut nodes = Vec::new();
                    let right = self.add(right, mid, before_right, &mut nodes);
                    (right, nodes)
                },
            );
            nodes.append(&mut on_right);
            (left, right)
        } else {
            (
                self.add(left, first, before, nodes),
                self.add(right, mid, before, nodes),
            )
        };
        let (node, bounds) = joined(left, right);
        nodes[own] = node;
        ((before + own) as u32, bounds)
    }

    /// The same as [`Self::add`], with all nodes of the tree so far in `nodes`, and with pauses.
    async fn add_with_pauses(
        &self,
        order: &mut [Placed],
        first: usize,
        nodes: &mut Vec<GpuBvhNode>,
    ) -> (u32, Aabb) {
        parallel::pause().await;
        if order.len() <= LEAST_SHARE {
            return self.add(order, first, 0, nodes);
        }
        let own = nodes.len();
        nodes.push(GpuBvhNode::new(Aabb::EMPTY, 0, 0, 0));
        let (left, right) = split(order);
        let mid = first + left.len();
        let left = Box::pin(self.add_with_pauses(left, first, nodes)).await;
        let right = Box::pin(self.add_with_pauses(right, mid, nodes)).await;
        let (node, bounds) = joined(left, right);
        nodes[own] = node;
        (own as u32, bounds)
    }

    /// How many nodes there are around this many triangles.
    fn nodes_around(&self, triangles: usize) -> usize {
        if triangles <= self.leaf_size {
            return 1;
        }
        let half = triangles / 2;
        1 + self.nodes_around(half) + self.nodes_around(triangles - half)
    }
}

/// Splits `order` into halves that lie beside each other.
fn split(order: &mut [Placed]) -> (&mut [Placed], &mut [Placed]) {
    let centroids = (order.iter()).fold(Aabb::EMPTY, |b, (centroid, _)| b.grow(*centroid));
    let axis = longest_axis(centroids.extent());
    let mid = order.len() / 2;
    order.select_nth_unstable_by(mid, |(a, _), (b, _)| a[axis].total_cmp(&b[axis]));
    order.split_at_mut(mid)
}

/// The node with these two in it, each given by its index and its box, and its own box. The two boxes
/// already have all of the triangles in them.
fn joined(left: (u32, Aabb), right: (u32, Aabb)) -> (GpuBvhNode, Aabb) {
    let bounds = left.1.union(right.1);
    (GpuBvhNode::new(bounds, left.0, right.0, 0), bounds)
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
    use futures_lite::future::block_on;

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
        // The larger one is built on several threads.
        for count in [1000, 50_000] {
            let tree = Tree::around(&scattered(count), 4);
            let leaves = tree.nodes.iter().filter(|node| node.is_leaf());
            let mut ranges: Vec<_> = leaves.map(GpuBvhNode::triangles).collect();
            ranges.sort_by_key(|range| range.start);
            let mut next = 0;
            for range in ranges {
                assert_eq!(range.start, next, "leaves must be contiguous and disjoint");
                assert!((1..=4).contains(&range.len()));
                next = range.end;
            }
            assert_eq!(next, count);

            let mut order = tree.order;
            order.sort_unstable();
            assert!(order.into_iter().eq(0..count as u32));
        }
    }

    /// A computer with several threads never builds the tree with pauses by itself.
    #[test]
    fn pauses_do_not_change_the_tree() {
        let triangles = scattered(50_000);
        let usual = Tree::around(&triangles, 4);
        let builder = Builder::new(&triangles, 4);
        let (mut order, mut nodes) = builder.start();
        block_on(builder.add_with_pauses(&mut order, 0, &mut nodes));
        let tree = Tree::new(nodes, order);
        assert_eq!((tree.nodes, tree.order), (usual.nodes, usual.order));
    }

    #[test]
    fn node_bounds_contain_their_contents() {
        for count in [500, 50_000] {
            let triangles = scattered(count);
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
