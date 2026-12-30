//! Turns a sampled SDF back into a triangle mesh, with naive surface nets.
//!
//! A cell here is a cube of eight neighbouring voxels. Each cell that the surface passes through
//! gets a vertex, at the average of the points where the surface crosses the cell's edges. If
//! several separate pieces of the surface pass through, called sheets, each gets its own. Each edge
//! between two voxels that the surface crosses becomes a quad, which joins the vertices of the four
//! cells around that edge. Last, each quad is cut into two triangles. The result is closed wherever
//! the surface stays inside the grid.

use glam::{UVec3, Vec3};

use crate::{field::Field, grid::SdfGrid, mesh::TriangleMesh};

mod quad;
mod sheets;

use quad::Quad;
pub use sheets::Sheet;
use sheets::{CELL_EDGES, edge_from, edges_of_sheets};

/// Makes a mesh of the surface of `field`, for example to export it. The positions are in the same
/// space as the grid.
///
/// The mesh is closed wherever the surface stays inside the grid. If a sparse field lacks a brick
/// where its surface is, the mesh has a hole there.
///
/// Nearly every edge has two triangles. An edge has four in the rare case that two sheets of the
/// surface pass through the same two cells side by side, and belong together in both. The mesh is
/// not manifold there, which some programs complain about.
pub fn surface_nets(field: &Field) -> TriangleMesh {
    SurfaceNet::new(field).into_mesh()
}

/// The surface of a field before it is cut into triangles: a vertex for each sheet of it in each
/// cell, joined by quads. This is for placing the vertices with something more exact than the grid.
/// The quads are cut to suit wherever the vertices are then.
pub struct SurfaceNet {
    grid: SdfGrid,
    /// The vertices, in the same space as the grid.
    pub positions: Vec<Vec3>,
    /// The sheet that each vertex stands for. Those in the same cell follow each other.
    sheets: Vec<Sheet>,
    quads: Vec<Quad>,
}

impl SurfaceNet {
    /// Finds the surface of `field`, with the vertices of the usual mesh: see [`surface_nets`].
    pub fn new(field: &Field) -> Self {
        let mut net = Self {
            grid: field.grid,
            positions: Vec::new(),
            sheets: Vec::new(),
            quads: Vec::new(),
        };
        if field.grid.resolution.min_element() < 2 {
            return net;
        }

        // There are only so many ways for a cell's corners to be solid, so each is worked out once.
        let edges_of_sheets: Vec<_> = (0..=u8::MAX).map(edges_of_sheets).collect();
        let mut first_vertices = FirstVertices::new(field.grid.resolution);
        let mut crossed = Vec::new();
        for cell in field.cells_that_may_cross() {
            let values = field.cube(cell);
            let inside = (0..8).fold(0u8, |bits, i| bits | u8::from(values[i] < 0.0) << i);
            if inside == 0 || inside == u8::MAX {
                continue;
            }
            first_vertices.insert(cell, net.positions.len() as u32);
            let edges_of_sheets = &edges_of_sheets[usize::from(inside)];
            let all_edges = edges_of_sheets.iter().fold(0, |all, edges| all | edges);
            for &edges in edges_of_sheets {
                let others = all_edges & !edges;
                let sheet = Sheet {
                    cell,
                    edges,
                    others,
                };
                net.positions.push(sheet_vertex(field, &sheet, &values));
                net.sheets.push(sheet);
            }
            crossed.push((cell, inside));
        }

        // The vertex of the sheet that crosses this edge of the cell, if the cell has one.
        let vertex_on = |cell: UVec3, edge: usize| {
            let first = first_vertices.get(cell)?;
            let mut in_cell = (net.sheets[first as usize..].iter()).take_while(|s| s.cell == cell);
            Some(first + in_cell.position(|sheet| sheet.crosses(edge))? as u32)
        };
        // These edges start at a cell's lowest voxel, so any edge that the surface crosses belongs
        // to a cell that it passes through.
        for (voxel, inside) in crossed {
            let quads = (0..3).filter_map(|axis| edge_quad(vertex_on, voxel, inside, axis));
            net.quads.extend(quads);
        }
        net
    }

    /// The sheet of the surface that each vertex stands for.
    pub fn sheets(&self) -> &[Sheet] {
        &self.sheets
    }

    /// Cuts the quads into triangles.
    pub fn into_mesh(self) -> TriangleMesh {
        let triangles = (self.quads.iter())
            .flat_map(|quad| quad.triangles(&self.grid, &self.positions))
            .collect();
        TriangleMesh {
            positions: self.positions,
            triangles,
        }
    }
}

/// The number of cells along each side of a block of [`FirstVertices`].
const BLOCK: u32 = 8;

/// Marks a missing block or a missing vertex.
const NONE: u32 = u32::MAX;

/// The first vertex of each cell that the surface passes through, looked up by the cell's lowest
/// voxel. Vertices are stored in blocks of cells, and only blocks with a vertex are stored.
struct FirstVertices {
    /// The number of blocks along each axis.
    size: UVec3,
    /// The position of each block in `blocks`, or [`NONE`].
    table: Vec<u32>,
    blocks: Vec<[u32; BLOCK.pow(3) as usize]>,
}

impl FirstVertices {
    fn new(resolution: UVec3) -> Self {
        let size = (resolution + BLOCK - 1) / BLOCK;
        Self {
            size,
            table: vec![NONE; size.element_product() as usize],
            blocks: Vec::new(),
        }
    }

    /// The position of `cell`'s block in the table, and of `cell` within that block.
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

/// The vertex of a sheet: the average of the points where it crosses the edges of its cell.
/// `values` are the field at the cell's corners.
fn sheet_vertex(field: &Field, sheet: &Sheet, values: &[f32; 8]) -> Vec3 {
    let corner = |i: usize| {
        let i = i as u32;
        let corner = sheet.cell + UVec3::new(i & 1, (i >> 1) & 1, (i >> 2) & 1);
        field.grid.voxel_center(corner)
    };
    let mut sum = Vec3::ZERO;
    for (edge, (a, b)) in CELL_EDGES.into_iter().enumerate() {
        if sheet.crosses(edge) {
            let (va, vb) = (values[a], values[b]);
            let (pa, pb) = (corner(a), corner(b));
            sum += pa + (pb - pa) * (va / (va - vb));
        }
    }
    sum / sheet.edges.count_ones() as f32
}

/// The quad across the edge from `voxel` to the next voxel along `axis`. It joins the vertices
/// of the four cells around the edge, counter-clockwise seen from outside. `vertex_on` gives the
/// vertex of a cell whose sheet crosses one of its edges. `inside` has a bit for each corner of the
/// voxel's own cell, set if that corner is in the solid.
///
/// The result is `None` if the surface does not cross the edge, or if a cell around the edge has
/// no vertex. That happens when the cell lies past the grid, or its brick is missing.
fn edge_quad(
    vertex_on: impl Fn(UVec3, usize) -> Option<u32>,
    voxel: UVec3,
    inside: u8,
    axis: usize,
) -> Option<Quad> {
    // `axis`, `u` and `v` are in cyclic order, so u × v points along +axis.
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    // The cells around the edge are the voxel's own and those before it along `u` and `v`.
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
        // The edge as this cell sees it, from its corner at `voxel`.
        let start = (du as usize) << u | (dv as usize) << v;
        vertex_on(cell, edge_from(start, axis))
    };
    // This order is counter-clockwise around +axis, which points outside when `voxel` is inside.
    let [a, b, c, d] = [vertex(1, 1)?, vertex(0, 1)?, vertex(0, 0)?, vertex(1, 0)?];
    let mut next = voxel;
    next[axis] += 1;
    Some(if inside {
        Quad {
            corners: [a, b, c, d],
            inside: voxel,
            outside: next,
        }
    } else {
        Quad {
            corners: [a, d, c, b],
            inside: next,
            outside: voxel,
        }
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::{geometry::Aabb, grid::SdfGrid, sparse::SparseField};

    /// Meshes `values` on `grid`, once as a dense field and once as a sparse one, and checks
    /// that the results agree.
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

    /// Samples `f` at the centre of every voxel of `grid`.
    fn sample(grid: &SdfGrid, f: impl Fn(Vec3) -> f32) -> Vec<f32> {
        grid.indices().map(|p| f(grid.voxel_center(p))).collect()
    }

    fn sphere(center: Vec3, radius: f32, resolution: u32) -> (SdfGrid, TriangleMesh) {
        let bounds = Aabb::new(center - radius, center + radius);
        let grid = SdfGrid::fit(&bounds, resolution, 4).unwrap();
        let values = sample(&grid, |p| (p - center).length() - radius);
        (grid, mesh(&grid, &values))
    }

    /// Checks that every directed edge appears once, and its reverse once. The mesh is then
    /// closed, and its triangles agree on which side is outside.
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

    /// Meshing a sparse field that lacks bricks where the surface is leaves holes there, but
    /// does not fail.
    #[test]
    fn a_field_missing_bricks_meshes_with_holes() {
        let (center, radius) = (Vec3::ZERO, 1.0);
        let bounds = Aabb::new(center - radius, center + radius);
        let grid = SdfGrid::fit(&bounds, 48, 4).unwrap();
        let values = sample(&grid, |p| (p - center).length() - radius);
        let whole = SparseField::from_dense(&Field::new(grid, &values).unwrap());
        // Take away every other brick.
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

        // The triangles face outward, and the volume is close to the true one.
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

    /// Two balls that nearly touch have cells that both pass through. Each then has a vertex of its
    /// own there, so no edge has more than two triangles.
    #[test]
    fn balls_that_nearly_touch_do_not_share_vertices() {
        let bounds = Aabb::new(Vec3::splat(-1.6), Vec3::splat(1.6));
        let grid = SdfGrid::fit(&bounds, 40, 2).unwrap();
        let towards = Vec3::new(1.0, 1.0, 0.2).normalize();
        let mut shared = 0;
        for step in 0..10 {
            let gap = 0.1 * step as f32 * grid.voxel_size;
            let middle = towards * (0.7 + 0.5 * gap);
            let values = sample(&grid, |p| {
                (p - middle).length().min((p + middle).length()) - 0.7
            });
            let net = SurfaceNet::new(&Field::new(grid, &values).unwrap());
            let sheets = net.sheets().windows(2);
            shared += sheets.filter(|pair| pair[0].cell == pair[1].cell).count();
            assert_closed_and_oriented(&mesh(&grid, &values));
        }
        assert!(shared > 0, "no cell had two sheets");
    }

    /// Three spheres along a long, flat grid are meshed closed and in the right place. Each is a
    /// different number of voxels from the grid's corner along every axis.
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
