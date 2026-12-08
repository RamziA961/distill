//! Indexed triangle meshes and the files they are written to.

use std::io::{self, Write};

use glam::Vec3;

use crate::geometry::Triangle;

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
            for v in [normal, t.a, t.b, t.c] {
                for x in v.to_array() {
                    out.write_all(&x.to_le_bytes())?;
                }
            }
            // Attribute byte count, unused.
            out.write_all(&0u16.to_le_bytes())?;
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
}
