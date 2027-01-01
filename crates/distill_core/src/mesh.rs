//! Meshes of triangles, and the files that they are read from and written to.

use std::io::{self, Write};

use glam::Vec3;
use rustc_hash::FxHashMap;

use crate::geometry::Triangle;

mod check;
mod crossings;
mod glb;
mod gltf;
mod obj;
pub(crate) mod sides;
mod stl;

pub use check::MeshCheck;

/// The reasons a mesh file could not be read. Lines and triangles are counted from 1.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReadMeshError {
    #[error("the vertex on line {0} is not three numbers")]
    Vertex(usize),
    #[error("the face on line {0} is not at least three vertices")]
    Face(usize),
    #[error("the face on line {0} names a vertex the file does not have")]
    MissingVertex(usize),
    #[error("triangle {0} has a corner that is not a number")]
    Triangle(usize),
    #[error("the file ends before its mesh does")]
    CutShort,
    #[error("it names a {0} it does not have")]
    Missing(&'static str),
    #[error("it is not put together as its format asks: {0}")]
    Malformed(String),
    #[error("it needs {0}, which is not supported")]
    Unsupported(String),
    #[error("the file it needs, {path}, cannot be read: {error}")]
    File { path: String, error: String },
    #[error("it has no triangles")]
    NoTriangles,
    #[error("it has more than {MOST_TRIANGLES} triangles, the most a mesh may have")]
    TooManyTriangles,
}

/// The most triangles a mesh may have when it is read. The limit is the same for every format,
/// so that a mesh read from any of them can be saved in an object and opened again.
#[cfg(not(test))]
pub(crate) const MOST_TRIANGLES: usize = 50_000_000;
/// A limit low enough to reach in tests.
#[cfg(test)]
pub(crate) const MOST_TRIANGLES: usize = 10_000;

/// Makes a mesh of `triangles`, turning corners in the same place into one vertex. A triangle
/// left with fewer than three corners has no area, and is dropped.
fn joined(triangles: &[[Vec3; 3]]) -> Result<TriangleMesh, ReadMeshError> {
    if triangles.len() > MOST_TRIANGLES {
        return Err(ReadMeshError::TooManyTriangles);
    }
    let mut mesh = TriangleMesh::default();
    let mut vertices: FxHashMap<[u32; 3], u32> = FxHashMap::default();
    for corners in triangles {
        let triangle = corners.map(|corner| {
            // Adding zero turns -0 into 0, as the two are equal but have different bits.
            let bits = (corner + Vec3::ZERO).to_array().map(f32::to_bits);
            *vertices.entry(bits).or_insert_with(|| {
                mesh.positions.push(corner);
                mesh.positions.len() as u32 - 1
            })
        });
        let [a, b, c] = triangle;
        if a != b && b != c && c != a {
            mesh.triangles.push(triangle);
        }
    }
    if mesh.is_empty() {
        return Err(ReadMeshError::NoTriangles);
    }
    Ok(mesh)
}

/// Reads a point from the next three of `words`, if they are numbers.
fn coordinates<'a>(words: &mut impl Iterator<Item = &'a str>) -> Option<Vec3> {
    let mut next = || words.next()?.parse().ok();
    let point = Vec3::new(next()?, next()?, next()?);
    point.is_finite().then_some(point)
}

/// A mesh of triangles, which is what distill imports and exports.
///
/// It can be read from STL, OBJ and glTF files, and written as STL, OBJ and `.glb`. Each triangle
/// is three indices into `positions`. Seen from outside, they go counter-clockwise.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TriangleMesh {
    /// The corners of the triangles, which can share them.
    pub positions: Vec<Vec3>,
    /// The three corners of each triangle, as indices into `positions`.
    pub triangles: Vec<[u32; 3]>,
}

impl TriangleMesh {
    /// Whether there are no triangles.
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    /// The triangle at `index`, with its corners looked up.
    pub fn triangle(&self, index: usize) -> Triangle {
        let [a, b, c] = self.triangles[index].map(|i| self.positions[i as usize]);
        Triangle::new(a, b, c)
    }

    /// All triangles, with their corners looked up.
    pub fn iter_triangles(&self) -> impl Iterator<Item = Triangle> + '_ {
        (0..self.triangles.len()).map(|i| self.triangle(i))
    }

    /// A normal for each corner of each triangle, for shading the mesh. It is the average of the
    /// normals of the triangles around that vertex, weighted by their areas. Triangles whose
    /// normal differs from this triangle's by more than `sharpest` radians are left out. Round
    /// surfaces therefore look round, and sharp edges stay sharp.
    pub fn corner_normals(&self, sharpest: f32) -> Vec<[Vec3; 3]> {
        // Each vector's length is twice the area of its triangle.
        let areas: Vec<Vec3> = (self.iter_triangles())
            .map(|t| (t.b - t.a).cross(t.c - t.a))
            .collect();
        let normals: Vec<Vec3> = areas.iter().map(|area| area.normalize_or_zero()).collect();
        let mut about = vec![Vec::new(); self.positions.len()];
        for (triangle, index) in self.triangles.iter().zip(0..) {
            for &vertex in triangle {
                about[vertex as usize].push(index);
            }
        }
        let least = sharpest.cos();
        (self.triangles.iter().zip(&normals))
            .map(|(triangle, &own)| {
                triangle.map(|vertex| {
                    let near = (about[vertex as usize].iter())
                        .filter(|&&other: &&usize| normals[other].dot(own) >= least);
                    let sum: Vec3 = near.map(|&other| areas[other]).sum();
                    sum.normalize_or(own)
                })
            })
            .collect()
    }

    /// The volume that a closed mesh encloses. It is positive when the triangles face outward.
    pub fn signed_volume(&self) -> f32 {
        // A large mesh has millions of tiny volumes to add, which an `f32` would round away.
        let volumes = (self.iter_triangles()).map(|t| f64::from(t.a.dot(t.b.cross(t.c)) / 6.0));
        volumes.sum::<f64>() as f32
    }

    /// The mesh, made `factor` times as large about the origin.
    pub fn scaled(mut self, factor: f32) -> Self {
        for position in &mut self.positions {
            *position *= factor;
        }
        self
    }

    /// Writes the mesh as Wavefront OBJ, with positions and faces only.
    pub fn write_obj(&self, mut out: impl Write) -> io::Result<()> {
        for p in &self.positions {
            writeln!(out, "v {} {} {}", p.x, p.y, p.z)?;
        }
        for [a, b, c] in &self.triangles {
            // OBJ indices start at 1.
            writeln!(out, "f {} {} {}", a + 1, b + 1, c + 1)?;
        }
        out.flush()
    }

    /// Writes the mesh as binary STL, with one normal per triangle.
    pub fn write_stl(&self, mut out: impl Write) -> io::Result<()> {
        let count = u32::try_from(self.triangles.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too many triangles"))?;

        let mut header = [0u8; 80];
        let name = b"distill";
        header[..name.len()].copy_from_slice(name);
        out.write_all(&header)?;
        out.write_all(&count.to_le_bytes())?;

        for t in self.iter_triangles() {
            let normal = (t.b - t.a).cross(t.c - t.a).normalize_or_zero();
            // The last two bytes give the number of attributes, which is zero.
            let mut record = [0; 50];
            let numbers = [normal, t.a, t.b, t.c].map(|v| v.to_array());
            for (bytes, x) in record
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(numbers.as_flattened())
            {
                *bytes = x.to_le_bytes();
            }
            out.write_all(&record)?;
        }
        out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_triangle() -> TriangleMesh {
        TriangleMesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            triangles: vec![[0, 1, 2]],
        }
    }

    #[test]
    fn obj_has_one_based_faces() {
        let mut out = Vec::new();
        one_triangle().write_obj(&mut out).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n"
        );
    }

    #[test]
    fn stl_has_header_count_and_normal() {
        let mut out = Vec::new();
        one_triangle().write_stl(&mut out).unwrap();
        assert_eq!(out.len(), 80 + 4 + 50);
        assert_eq!(u32::from_le_bytes(out[80..84].try_into().unwrap()), 1);
        let normal_z = f32::from_le_bytes(out[92..96].try_into().unwrap());
        assert_eq!(normal_z, 1.0);
    }

    /// A mesh read from any format can be saved as a GLB in an object, and that object must open
    /// again.
    #[test]
    fn a_mesh_has_the_same_most_triangles_in_every_format() {
        let strip = |triangles: usize| TriangleMesh {
            positions: (0..triangles + 2)
                .map(|i| Vec3::new(i as f32, (i % 2) as f32, 0.0))
                .collect(),
            triangles: (0..triangles as u32).map(|i| [i, i + 1, i + 2]).collect(),
        };
        let read = |mesh: &TriangleMesh| {
            let (mut obj, mut stl, mut glb) = (Vec::new(), Vec::new(), Vec::new());
            mesh.write_obj(&mut obj).unwrap();
            mesh.write_stl(&mut stl).unwrap();
            mesh.write_glb(&mut glb).unwrap();
            [
                TriangleMesh::read_obj(str::from_utf8(&obj).unwrap()),
                TriangleMesh::read_stl(&stl),
                TriangleMesh::read_gltf(&glb, |_| unreachable!()),
            ]
        };
        let most = strip(MOST_TRIANGLES);
        assert!(read(&most).iter().all(|read| read.as_ref() == Ok(&most)));
        for read in read(&strip(MOST_TRIANGLES + 1)) {
            assert_eq!(read, Err(ReadMeshError::TooManyTriangles));
        }
    }

    #[test]
    fn unit_cube_corner_tetrahedron_volume() {
        // Seen from outside, the faces wind counter-clockwise.
        let mesh = TriangleMesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z],
            triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        };
        assert!((mesh.signed_volume() - 1.0 / 6.0).abs() < 1e-6);
    }

    /// Two squares that meet along the y axis, bent by `angle` from flat.
    fn folded(angle: f32) -> TriangleMesh {
        let far = Vec3::new(angle.cos(), 0.0, angle.sin());
        TriangleMesh {
            positions: vec![
                -Vec3::X,
                Vec3::Y - Vec3::X,
                Vec3::ZERO,
                Vec3::Y,
                far,
                far + Vec3::Y,
            ],
            triangles: vec![[0, 2, 1], [2, 3, 1], [2, 4, 3], [4, 5, 3]],
        }
    }

    #[test]
    fn a_shallow_fold_is_shaded_round_and_a_sharp_one_is_not() {
        let normals = |angle: f32| folded(angle).corner_normals(1.0);
        // This is the first triangle's corner on the fold. Its normal lies between those of the
        // two squares, or is the triangle's own.
        let round = normals(0.5)[0][1];
        assert!(round.x < -0.1 && round.z > 0.9, "{round}");
        assert_eq!(normals(1.5)[0][1], Vec3::Z);
        // Away from the fold, the normal is the triangle's own in both cases.
        assert_eq!(normals(0.5)[0][0], Vec3::Z);
    }
}
