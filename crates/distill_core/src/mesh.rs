//! Indexed triangle meshes, and the files they are read from and written to.

use std::io::{self, Write};

use glam::Vec3;
use rustc_hash::FxHashMap;

use crate::geometry::Triangle;

mod glb;
mod gltf;
mod obj;
mod stl;

/// Why a mesh file could not be read. Lines and triangles are counted from 1.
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
}

/// The mesh of `triangles`, corners in the same place made one vertex.
fn joined(triangles: &[[Vec3; 3]]) -> TriangleMesh {
    let mut mesh = TriangleMesh::default();
    let mut vertices: FxHashMap<[u32; 3], u32> = FxHashMap::default();
    for corners in triangles {
        let triangle = corners.map(|corner| {
            // Adding zero makes -0 the 0 it equals.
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
    mesh
}

/// The point the next three of `words` give, if they are numbers.
fn coordinates<'a>(words: &mut impl Iterator<Item = &'a str>) -> Option<Vec3> {
    let mut next = || words.next()?.parse().ok();
    let point = Vec3::new(next()?, next()?, next()?);
    point.is_finite().then_some(point)
}

/// An indexed triangle mesh. Triangles wind counter-clockwise seen from outside.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TriangleMesh {
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
}

impl TriangleMesh {
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    pub fn triangle(&self, index: usize) -> Triangle {
        let [a, b, c] = self.triangles[index].map(|i| self.positions[i as usize]);
        Triangle::new(a, b, c)
    }

    pub fn iter_triangles(&self) -> impl Iterator<Item = Triangle> + '_ {
        (0..self.triangles.len()).map(|i| self.triangle(i))
    }

    /// A normal for each corner of each triangle, to shade the mesh by: the normals of the
    /// triangles about its vertex, by their areas, but for those turned more than
    /// `sharpest` radians from its own. So what is round looks round, and edges stay sharp.
    pub fn corner_normals(&self, sharpest: f32) -> Vec<[Vec3; 3]> {
        // As long as twice the triangles' areas.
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

    /// Volume enclosed by a closed mesh: positive when triangles face outward.
    pub fn signed_volume(&self) -> f32 {
        self.iter_triangles()
            .map(|t| t.a.dot(t.b.cross(t.c)) / 6.0)
            .sum()
    }

    /// Writes the mesh as Wavefront OBJ: positions and faces only.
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

    /// Writes the mesh as binary STL, with a face normal per triangle.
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
            // The last two bytes count attributes, of which there are none.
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

    #[test]
    fn unit_cube_corner_tetrahedron_volume() {
        // Faces wound counter-clockwise seen from outside.
        let mesh = TriangleMesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z],
            triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        };
        assert!((mesh.signed_volume() - 1.0 / 6.0).abs() < 1e-6);
    }

    /// Two squares meeting at `angle`, from flat, along the y axis.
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
        // The first triangle's corner on the fold: between both squares' normals, or its own.
        let round = normals(0.5)[0][1];
        assert!(round.x < -0.1 && round.z > 0.9, "{round}");
        assert_eq!(normals(1.5)[0][1], Vec3::Z);
        // Away from the fold, its own either way.
        assert_eq!(normals(0.5)[0][0], Vec3::Z);
    }
}
