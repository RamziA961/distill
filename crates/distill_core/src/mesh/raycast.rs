//! Finds the triangle that a ray meets first, such as the one under the pointer.

use glam::Vec3;

use super::TriangleMesh;
use crate::{
    geometry::Triangle,
    tree::{GpuBvhNode, Tree},
};

/// How many triangles the smallest boxes have.
const LEAF_SIZE: usize = 4;

/// The triangles of a mesh, sorted so that a ray only has to be compared with a few of them.
pub struct Raycaster {
    triangles: Vec<Triangle>,
    /// `None` if there are no triangles.
    tree: Option<Tree>,
}

impl Raycaster {
    /// Sorts the triangles of `mesh`. If there is only one thread, this pauses in between.
    pub async fn new(mesh: &TriangleMesh) -> Self {
        let triangles: Vec<_> = mesh.iter_triangles().collect();
        let tree = match triangles.is_empty() {
            true => None,
            false => Some(Tree::around_with_pauses(&triangles, LEAF_SIZE).await),
        };
        Self { triangles, tree }
    }

    /// The triangles, in the order of the mesh.
    pub fn triangles(&self) -> &[Triangle] {
        &self.triangles
    }

    /// The position in the mesh of the first triangle that the ray from `origin` along `direction`
    /// meets, from either side.
    pub fn first(&self, origin: Vec3, direction: Vec3) -> Option<u32> {
        let tree = self.tree.as_ref()?;
        let mut nearest = None;
        let mut closest = f32::INFINITY;
        let entry = |node: &GpuBvhNode| {
            let [enters, _] = node.bounds().crossed_by(origin, direction)?;
            Some(enters)
        };
        let mut to_see: Vec<_> = (entry(&tree.nodes[0]).map(|at| (at, &tree.nodes[0])))
            .into_iter()
            .collect();
        while let Some((at, node)) = to_see.pop() {
            if at > closest {
                continue;
            }
            if node.is_leaf() {
                for triangle in tree.triangles_in(node) {
                    let hit = self.triangles[*triangle as usize].hit(origin, direction);
                    if let Some(at) = hit.filter(|at| *at < closest) {
                        (nearest, closest) = (Some(*triangle), at);
                    }
                }
                continue;
            }
            let children = [node.left, node.right].map(|child| &tree.nodes[child as usize]);
            let start = to_see.len();
            to_see.extend(
                children
                    .into_iter()
                    .filter_map(|node| Some((entry(node)?, node))),
            );
            // The closer one is seen first, which often makes the other one unnecessary.
            to_see[start..].sort_by(|a, b| b.0.total_cmp(&a.0));
        }
        nearest
    }
}

#[cfg(test)]
mod tests {
    use futures_lite::future::block_on;

    use super::*;
    use crate::random::{Random, scattered};

    fn mesh(triangles: &[Triangle]) -> TriangleMesh {
        TriangleMesh {
            positions: triangles.iter().flat_map(|t| [t.a, t.b, t.c]).collect(),
            triangles: (0..triangles.len() as u32)
                .map(|i| [3 * i, 3 * i + 1, 3 * i + 2])
                .collect(),
        }
    }

    #[test]
    fn it_finds_the_same_triangle_as_looking_at_all_of_them() {
        let triangles = scattered(2000);
        let raycaster = block_on(Raycaster::new(&mesh(&triangles)));
        let mut random = Random(7);
        let mut met = 0;
        for _ in 0..500 {
            let origin = 30.0 * random.point() - 10.0;
            let direction = 10.0 * random.point() - origin;
            let expected = (triangles.iter().zip(0..))
                .filter_map(|(triangle, i)| Some((triangle.hit(origin, direction)?, i)))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, i)| i);
            assert_eq!(raycaster.first(origin, direction), expected);
            met += usize::from(expected.is_some());
        }
        assert!((100..500).contains(&met), "{met} rays meet something");
    }

    /// Rounding could make a ray miss all triangles around the point that it is aimed at.
    #[test]
    fn no_ray_slips_through_between_triangles() {
        const SIDE: u32 = 200;
        let corner = |i: u32| {
            let at = Vec3::new((i % SIDE) as f32, (i / SIDE) as f32, 0.0) / SIDE as f32;
            at.with_z(0.02 * (9.0 * at.x).sin() * (7.0 * at.y).cos())
        };
        let inner = (0..SIDE - 1).flat_map(|y| (0..SIDE - 1).map(move |x| y * SIDE + x));
        let sheet = TriangleMesh {
            positions: (0..SIDE * SIDE).map(corner).collect(),
            triangles: inner
                .flat_map(|i| [[i, i + 1, i + SIDE + 1], [i, i + SIDE + 1, i + SIDE]])
                .collect(),
        };
        let raycaster = block_on(Raycaster::new(&sheet));
        let eye = Vec3::new(0.9, 1.3, 4.0);
        let missed = (0..SIDE * SIDE)
            .filter(|i| {
                [i % SIDE, i / SIDE]
                    .iter()
                    .all(|at| (1..SIDE - 1).contains(at))
            })
            .filter(|i| {
                let direction = (corner(*i) - eye).normalize();
                raycaster.first(eye, direction).is_none()
            });
        assert_eq!(missed.count(), 0);
    }

    /// This direction is 0 along two axes, which the boxes have to allow.
    #[test]
    fn a_ray_along_an_axis_meets_what_is_in_front_of_it() {
        let at = |x: f32| {
            let [a, b, c] = [Vec3::ZERO, Vec3::Y, Vec3::Z].map(|corner| corner + x * Vec3::X);
            Triangle::new(a, b, c)
        };
        let raycaster = block_on(Raycaster::new(&mesh(&[at(3.0), at(1.0), at(-1.0)])));
        let origin = Vec3::new(0.0, 0.2, 0.2);
        assert_eq!(raycaster.first(origin, Vec3::X), Some(1));
        assert_eq!(raycaster.first(origin, Vec3::NEG_X), Some(2));
        assert_eq!(raycaster.first(origin, Vec3::Y), None);
        // This one runs along two sides of the flat box around the triangle.
        let along_edge = Vec3::new(0.0, 0.0, 0.2);
        assert_eq!(raycaster.first(along_edge, Vec3::X), Some(1));
        assert_eq!(
            block_on(Raycaster::new(&mesh(&[]))).first(origin, Vec3::X),
            None
        );
    }
}
