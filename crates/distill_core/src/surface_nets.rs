//! Turns a sampled SDF back into a triangle mesh with naive surface nets.
//!
//! Each cell of eight neighbouring voxels that the surface passes through gets one vertex,
//! at the average of the points where the surface crosses the cell's edges. Each voxel
//! edge the surface crosses becomes a quad joining the four cells around that edge. The
//! result is closed wherever the surface stays inside the grid.

use glam::{UVec3, Vec3};

use crate::{field::Field, mesh::TriangleMesh};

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

/// Meshes the surface where `field` changes sign; negative is inside. Positions are in
/// the grid's space. Only cells that can hold the surface are visited: of a sparse field,
/// those in its bricks. A sparse field missing a brick where the surface is, which a field
/// that is not whole can be, meshes with a hole there.
pub fn surface_nets(field: &Field) -> TriangleMesh {
    let mut mesh = TriangleMesh::default();
    if field.grid.resolution.min_element() < 2 {
        return mesh;
    }

    let mut vertices = Vertices::new(field.grid.resolution);
    let mut crossed = Vec::new();
    for cell in field.cells_that_may_cross() {
        let values = field.cube(cell);
        let inside = (0..8).fold(0u8, |bits, i| bits | u8::from(values[i] < 0.0) << i);
        if inside == 0 || inside == u8::MAX {
            continue;
        }
        vertices.insert(cell, mesh.positions.len() as u32);
        mesh.positions.push(cell_vertex(field, cell, &values));
        crossed.push((cell, inside));
    }

    // Each edge leads from a cell's lowest voxel, so it is one of a crossed cell's.
    for (voxel, inside) in crossed {
        for axis in 0..3 {
            if let Some([a, b, c, d]) = edge_quad(&vertices, voxel, inside, axis) {
                mesh.triangles.push([a, b, c]);
                mesh.triangles.push([a, c, d]);
            }
        }
    }
    mesh
}

/// Cells along each side of a block of [`Vertices`].
const BLOCK: u32 = 8;

/// No block, or no vertex.
const NONE: u32 = u32::MAX;

/// The vertex of each cell the surface passes through, by the cell's lowest voxel: held in
/// blocks of cells, only where there are any.
struct Vertices {
    /// Blocks along each axis.
    size: UVec3,
    /// Each block's place in `blocks`, or [`NONE`].
    table: Vec<u32>,
    blocks: Vec<[u32; BLOCK.pow(3) as usize]>,
}

impl Vertices {
    fn new(resolution: UVec3) -> Self {
        let size = (resolution + BLOCK - 1) / BLOCK;
        Self {
            size,
            table: vec![NONE; size.element_product() as usize],
            blocks: Vec::new(),
        }
    }

    /// Where `cell`'s block is in the table, and `cell` in the block.
    fn place(&self, cell: UVec3) -> (usize, usize) {
        let linear = |index: UVec3, size: UVec3| {
            (index.x + index.y * size.x + index.z * size.x * size.y) as usize
        };
        (
            linear(cell / BLOCK, self.size),
            linear(cell % BLOCK, UVec3::splat(BLOCK)),
        )
    }

    fn insert(&mut self, cell: UVec3, vertex: u32) {
        let (block, local) = self.place(cell);
        if self.table[block] == NONE {
            self.table[block] = self.blocks.len() as u32;
            self.blocks.push([NONE; BLOCK.pow(3) as usize]);
        }
        self.blocks[self.table[block] as usize][local] = vertex;
    }

    fn get(&self, cell: UVec3) -> Option<u32> {
        let (block, local) = self.place(cell);
        let block = self.blocks.get(self.table[block] as usize)?;
        Some(block[local]).filter(|&vertex| vertex != NONE)
    }
}

/// The vertex of the cell whose lowest voxel is `cell`, with `values` at its corners, on both
/// sides of the surface: the average of where the surface crosses its edges.
fn cell_vertex(field: &Field, cell: UVec3, values: &[f32; 8]) -> Vec3 {
    let corner = |i: usize| {
        let i = i as u32;
        let corner = cell + UVec3::new(i & 1, (i >> 1) & 1, (i >> 2) & 1);
        field.grid.voxel_center(corner)
    };
    let mut sum = Vec3::ZERO;
    let mut crossings = 0;
    for (a, b) in CELL_EDGES {
        let (va, vb) = (values[a], values[b]);
        if (va < 0.0) != (vb < 0.0) {
            let (pa, pb) = (corner(a), corner(b));
            sum += pa + (pb - pa) * (va / (va - vb));
            crossings += 1;
        }
    }
    sum / crossings as f32
}

/// The quad across the edge from `voxel` to the next along `axis`, joining the vertices of
/// the four cells around it, counter-clockwise seen from outside. `inside` has a bit for each
/// corner of the voxel's own cell in the solid. `None` if the surface does not cross the edge,
/// or a cell around it has no vertex: it lies past the grid, or its brick is missing.
fn edge_quad(vertices: &Vertices, voxel: UVec3, inside: u8, axis: usize) -> Option<[u32; 4]> {
    // (axis, u, v) is a cyclic order, so u × v points along +axis.
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    // The cells around the edge are the voxel's own and those before it across the edge.
    if voxel[u] == 0 || voxel[v] == 0 {
        return None;
    }
    let next_inside = inside >> (1 << axis) & 1 == 1;
    let inside = inside & 1 == 1;
    if inside == next_inside {
        return None;
    }

    let vertex = |du: u32, dv: u32| {
        let mut cell = voxel;
        cell[u] -= du;
        cell[v] -= dv;
        vertices.get(cell)
    };
    // Counter-clockwise around +axis, which points outside when `voxel` is inside.
    let [a, b, c, d] = [vertex(1, 1)?, vertex(0, 1)?, vertex(0, 0)?, vertex(1, 0)?];
    Some(if inside { [a, b, c, d] } else { [a, d, c, b] })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::{geometry::Aabb, grid::SdfGrid, sparse::SparseField};

    /// Meshes `values` on `grid`, as it is and held sparse, which must agree.
    fn mesh(grid: &SdfGrid, values: &[f32]) -> TriangleMesh {
        let dense = Field::new(*grid, values).unwrap();
        let mesh = surface_nets(&dense);
        let sparse = SparseField::from_dense(&dense);
        let from_sparse = surface_nets(&Field::sparse(&sparse));
        assert_eq!(mesh.triangles.len(), from_sparse.triangles.len());
        let mut a = mesh.positions.clone();
        let mut b = from_sparse.positions.clone();
        for positions in [&mut a, &mut b] {
            positions.sort_by(|p, q| p.to_array().partial_cmp(&q.to_array()).unwrap());
        }
        assert_eq!(a, b, "the sparse field meshes otherwise");
        mesh
    }

    /// Samples `f` at every voxel center of `grid`.
    fn sample(grid: &SdfGrid, f: impl Fn(Vec3) -> f32) -> Vec<f32> {
        grid.indices().map(|p| f(grid.voxel_center(p))).collect()
    }

    fn sphere(center: Vec3, radius: f32, resolution: u32) -> (SdfGrid, TriangleMesh) {
        let bounds = Aabb::new(center - radius, center + radius);
        let grid = SdfGrid::fit(&bounds, resolution, 4).unwrap();
        let values = sample(&grid, |p| (p - center).length() - radius);
        (grid, mesh(&grid, &values))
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

    /// A sparse field missing bricks where the surface is meshes with holes there, rather
    /// than failing.
    #[test]
    fn a_field_missing_bricks_meshes_with_holes() {
        let (center, radius) = (Vec3::ZERO, 1.0);
        let bounds = Aabb::new(center - radius, center + radius);
        let grid = SdfGrid::fit(&bounds, 48, 4).unwrap();
        let values = sample(&grid, |p| (p - center).length() - radius);
        let whole = SparseField::from_dense(&Field::new(grid, &values).unwrap());
        // Every other brick taken away.
        let mut held = 0;
        let table = whole
            .table()
            .iter()
            .map(|&slot| {
                if slot == u32::MAX {
                    return slot;
                }
                held += 1;
                if held % 2 == 0 { u32::MAX } else { slot }
            })
            .collect();
        let holed = SparseField::from_parts(
            grid,
            whole.coarse().to_vec(),
            table,
            whole.bricks().to_vec(),
        )
        .unwrap();
        let mesh = surface_nets(&Field::sparse(&holed));
        let all = surface_nets(&Field::sparse(&whole));
        assert!(!mesh.is_empty());
        assert!(mesh.triangles.len() < all.triangles.len());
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
        let mesh = mesh(&grid, &values);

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
        let mesh = mesh(&grid, &values);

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
        assert!(mesh(&grid, &vec![1.0; grid.voxel_count()]).is_empty());
        assert!(mesh(&grid, &vec![-1.0; grid.voxel_count()]).is_empty());
    }
}
