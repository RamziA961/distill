//! Turns a sampled SDF back into a triangle mesh with naive surface nets.
//!
//! Each cell of eight neighbouring voxels that the surface passes through gets one vertex,
//! at the average of the points where the surface crosses the cell's edges. Each voxel
//! edge the surface crosses becomes a quad joining the four cells around that edge. The
//! result is closed wherever the surface stays inside the grid.

use glam::{UVec3, Vec3};

use crate::{grid::SdfGrid, mesh::TriangleMesh};

/// The 12 edges of a cell as pairs of corner numbers; corner bit 0 is +x, bit 1 +y, bit 2 +z.
const CELL_EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

/// Meshes the surface where `values` changes sign. `values` holds one value per voxel of
/// `grid`, in [`SdfGrid::linear_index`] order; negative is inside. Positions are in the
/// grid's space.
///
/// # Panics
///
/// If `values` does not hold exactly one value per voxel.
pub fn surface_nets(grid: &SdfGrid, values: &[f32]) -> TriangleMesh {
    assert_eq!(
        values.len(),
        grid.voxel_count(),
        "one value per voxel is needed"
    );

    let n = grid.resolution;
    if n.min_element() < 2 {
        return TriangleMesh::default();
    }
    let cells = n - 1;
    let value = |p: UVec3| values[grid.linear_index(p)];
    let cell_index = |c: UVec3| {
        c.x as usize + (c.y as usize + c.z as usize * cells.y as usize) * cells.x as usize
    };

    let mut mesh = TriangleMesh::default();
    let mut cell_vertex = vec![u32::MAX; cells.as_usizevec3().element_product()];

    // One vertex per cell the surface passes through.
    for z in 0..cells.z {
        for y in 0..cells.y {
            for x in 0..cells.x {
                let cell = UVec3::new(x, y, z);
                let corners: [UVec3; 8] = std::array::from_fn(|i| {
                    cell + UVec3::new(i as u32 & 1, (i as u32 >> 1) & 1, (i as u32 >> 2) & 1)
                });
                let corner_values = corners.map(value);

                let mut sum = Vec3::ZERO;
                let mut crossings = 0;
                for (a, b) in CELL_EDGES {
                    let (va, vb) = (corner_values[a], corner_values[b]);
                    if (va < 0.0) != (vb < 0.0) {
                        let pa = grid.voxel_center(corners[a]);
                        let pb = grid.voxel_center(corners[b]);
                        sum += pa + (pb - pa) * (va / (va - vb));
                        crossings += 1;
                    }
                }

                if crossings > 0 {
                    cell_vertex[cell_index(cell)] = mesh.positions.len() as u32;
                    mesh.positions.push(sum / crossings as f32);
                }
            }
        }
    }

    // One quad per voxel edge the surface crosses, joining the four cells around it.
    for z in 0..n.z {
        for y in 0..n.y {
            for x in 0..n.x {
                let a = UVec3::new(x, y, z);
                let inside = value(a) < 0.0;

                for axis in 0..3 {
                    // (axis, u, v) is a cyclic order, so u × v points along +axis.
                    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                    if a[axis] + 1 >= n[axis]
                        || a[u] == 0
                        || a[v] == 0
                        || a[u] >= n[u] - 1
                        || a[v] >= n[v] - 1
                    {
                        continue;
                    }
                    let mut b = a;
                    b[axis] += 1;
                    if inside == (value(b) < 0.0) {
                        continue;
                    }

                    let around = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(du, dv)| {
                        let mut c = a;
                        c[u] = c[u] + du - 1;
                        c[v] = c[v] + dv - 1;
                        cell_vertex[cell_index(c)]
                    });
                    // Counter-clockwise around +axis. The outside lies towards +axis when
                    // `a` is inside, so reverse the quad otherwise.
                    let [q0, q1, q2, q3] = if inside {
                        around
                    } else {
                        [around[0], around[3], around[2], around[1]]
                    };
                    mesh.triangles.push([q0, q1, q2]);
                    mesh.triangles.push([q0, q2, q3]);
                }
            }
        }
    }

    mesh
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::geometry::Aabb;

    /// Samples `f` at every voxel center of `grid`.
    fn sample(grid: &SdfGrid, f: impl Fn(Vec3) -> f32) -> Vec<f32> {
        grid.indices().map(|p| f(grid.voxel_center(p))).collect()
    }

    fn sphere(center: Vec3, radius: f32, resolution: u32) -> (SdfGrid, TriangleMesh) {
        let bounds = Aabb::new(center - radius, center + radius);
        let grid = SdfGrid::fit(&bounds, resolution, 4).unwrap();
        let values = sample(&grid, |p| (p - center).length() - radius);
        (grid, surface_nets(&grid, &values))
    }

    /// Every directed edge appears once and its reverse once: the mesh is closed and its
    /// triangles agree on which side is outside.
    fn assert_closed_and_oriented(mesh: &TriangleMesh) {
        let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
        for [a, b, c] in &mesh.triangles {
            for edge in [(*a, *b), (*b, *c), (*c, *a)] {
                *edges.entry(edge).or_default() += 1;
            }
        }
        for (&(a, b), &count) in &edges {
            assert_eq!(count, 1, "edge {a}->{b} is used {count} times");
            assert_eq!(edges.get(&(b, a)), Some(&1), "edge {a}->{b} has no twin");
        }
    }

    #[test]
    fn sphere_round_trips_within_a_voxel() {
        let (center, radius) = (Vec3::new(0.3, -1.2, 2.0), 1.5);
        let (grid, mesh) = sphere(center, radius, 48);

        assert!(!mesh.is_empty());
        for p in &mesh.positions {
            let error = ((*p - center).length() - radius).abs();
            assert!(
                error < grid.voxel_size,
                "vertex {p} is {error} from the sphere"
            );
        }
        assert_closed_and_oriented(&mesh);

        // Outward-facing, and close to the true volume.
        let volume = mesh.signed_volume();
        let expected = 4.0 / 3.0 * std::f32::consts::PI * radius.powi(3);
        assert!(
            (volume - expected).abs() / expected < 0.02,
            "volume {volume}, expected {expected}"
        );
    }

    #[test]
    fn two_separate_shapes_stay_separate_and_closed() {
        let bounds = Aabb::new(Vec3::splat(-3.0), Vec3::splat(3.0));
        let grid = SdfGrid::fit(&bounds, 40, 2).unwrap();
        let a = Vec3::new(-1.5, 0.0, 0.0);
        let b = Vec3::new(1.5, 0.0, 0.0);
        let values = sample(&grid, |p| {
            ((p - a).length() - 1.0).min((p - b).length() - 1.0)
        });
        let mesh = surface_nets(&grid, &values);

        assert_closed_and_oriented(&mesh);
        assert!(mesh.positions.iter().all(|p| p.x.abs() > 0.4));
        assert!(mesh.signed_volume() > 0.0);
    }

    /// Three spheres along a long, flat box grid, each a different number of voxels from
    /// the grid's corner along every axis, come out closed and in place.
    #[test]
    fn a_box_grid_meshes_like_a_cube() {
        let bounds = Aabb::new(Vec3::new(-6.0, -1.0, -0.5), Vec3::new(6.0, 1.0, 0.5));
        let grid = SdfGrid::fit(&bounds, 120, 4).unwrap();
        assert!(grid.resolution.x > 2 * grid.resolution.y && grid.resolution.y > grid.resolution.z);
        let centres = [
            Vec3::new(-4.0, 0.3, 0.0),
            Vec3::ZERO,
            Vec3::new(4.5, -0.2, 0.1),
        ];
        let radius = 0.45;
        let values = sample(&grid, |p| {
            centres
                .iter()
                .map(|c| (p - *c).length() - radius)
                .fold(f32::MAX, f32::min)
        });
        let mesh = surface_nets(&grid, &values);

        assert_closed_and_oriented(&mesh);
        for p in &mesh.positions {
            let error = centres
                .iter()
                .map(|c| ((*p - *c).length() - radius).abs())
                .fold(f32::MAX, f32::min);
            assert!(
                error < grid.voxel_size,
                "vertex {p} is {error} from the spheres"
            );
        }
        let expected = 3.0 * 4.0 / 3.0 * std::f32::consts::PI * radius.powi(3);
        let volume = mesh.signed_volume();
        assert!(
            (volume - expected).abs() / expected < 0.05,
            "volume {volume}, expected {expected}"
        );
    }

    #[test]
    fn field_without_a_surface_gives_an_empty_mesh() {
        let grid = SdfGrid::fit(&Aabb::new(Vec3::ZERO, Vec3::ONE), 8, 1).unwrap();
        assert!(surface_nets(&grid, &vec![1.0; grid.voxel_count()]).is_empty());
        assert!(surface_nets(&grid, &vec![-1.0; grid.voxel_count()]).is_empty());
    }
}
