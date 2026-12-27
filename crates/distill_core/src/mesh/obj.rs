//! Reads Wavefront OBJ. Only positions and faces are needed to make a field, so normals, texture
//! coordinates, materials, groups and curves are ignored.

use super::{ReadMeshError, TriangleMesh, coordinates, joined};

impl TriangleMesh {
    /// Reads an OBJ file's `text` as one mesh, whatever objects and groups it has. A face with
    /// more than three corners is cut into a fan of triangles around its first corner. Corners
    /// in exactly the same place become one vertex, as in the other formats, and a triangle left
    /// with fewer than three corners is dropped.
    pub fn read_obj(text: &str) -> Result<Self, ReadMeshError> {
        let mut mesh = Self::default();
        // The highest vertex number that any face uses, and the line it is on. A face may come
        // before its vertices.
        let mut furthest = (0, 0);
        let mut lines = text.lines().zip(1..);
        while let Some((start, line)) = lines.next() {
            // A line that ends in a backslash continues on the next line.
            let mut joined = String::new();
            let mut statement = start;
            while let Some(part) = statement.trim_end().strip_suffix('\\') {
                joined.push_str(part);
                joined.push(' ');
                statement = lines.next().map_or("", |(next, _)| next);
            }
            if !joined.is_empty() {
                joined.push_str(statement);
                statement = &joined;
            }

            let statement = statement.split('#').next().unwrap_or_default();
            let mut words = statement.split_whitespace();
            match words.next() {
                Some("v") => {
                    // A weight or a colour may follow the position.
                    let position = coordinates(&mut words).ok_or(ReadMeshError::Vertex(line))?;
                    mesh.positions.push(position);
                }
                Some("f") => {
                    let corners = words
                        .map(|corner| vertex_index(corner, mesh.positions.len()))
                        .collect::<Option<Vec<u32>>>()
                        .ok_or(ReadMeshError::Face(line))?;
                    let [first, rest @ ..] = &corners[..] else {
                        return Err(ReadMeshError::Face(line));
                    };
                    if rest.len() < 2 {
                        return Err(ReadMeshError::Face(line));
                    }
                    let last = corners.iter().max().copied().unwrap_or_default();
                    furthest = furthest.max((last, line));
                    mesh.triangles
                        .extend(rest.windows(2).map(|pair| [*first, pair[0], pair[1]]));
                }
                _ => {}
            }
        }
        if mesh.is_empty() {
            return Err(ReadMeshError::NoTriangles);
        }
        if furthest.0 as usize >= mesh.positions.len() {
            return Err(ReadMeshError::MissingVertex(furthest.1));
        }
        let corners: Vec<_> = (mesh.iter_triangles()).map(|t| [t.a, t.b, t.c]).collect();
        joined(&corners)
    }
}

/// The index, from 0, of the vertex that a face's `corner` names, when `read` vertices have been
/// read so far. `7`, `7/1`, `7//3` and `7/1/3` all name the seventh vertex, and `-1` names the
/// last one read.
fn vertex_index(corner: &str, read: usize) -> Option<u32> {
    let index: i64 = corner.split('/').next()?.parse().ok()?;
    let from_zero = match index {
        1.. => index - 1,
        0 => return None,
        _ => i64::try_from(read).ok()? + index,
    };
    u32::try_from(from_zero).ok()
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    const SQUARE: &str = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\n";

    fn triangles(faces: &str) -> Result<Vec<[u32; 3]>, ReadMeshError> {
        TriangleMesh::read_obj(&format!("{SQUARE}{faces}")).map(|mesh| mesh.triangles)
    }

    #[test]
    fn a_mesh_reads_back_as_written() {
        let mesh = TriangleMesh {
            positions: vec![Vec3::ZERO, Vec3::new(0.1, -2.5e-7, 3.0e9), Vec3::Y],
            triangles: vec![[0, 1, 2], [2, 1, 0]],
        };
        let mut text = Vec::new();
        mesh.write_obj(&mut text).unwrap();
        let text = String::from_utf8(text).unwrap();
        assert_eq!(TriangleMesh::read_obj(&text), Ok(mesh));
    }

    #[test]
    fn faces_name_vertices_in_every_way_obj_has() {
        let square = Ok(vec![[0, 1, 2], [0, 2, 3]]);
        for face in [
            "f 1 2 3 4",
            "f 1/9 2/9 3/9 4/9",
            "f 1//9 2//9 3//9 4//9",
            "f 1/9/9 2/9/9 3/9/9 4/9/9",
            "f -4 -3 -2 -1",
            "f 1 2 \\\n 3 4 # a square",
        ] {
            assert_eq!(triangles(face), square, "{face}");
        }
    }

    #[test]
    fn what_a_field_does_not_need_is_passed_over() {
        let text = "mtllib a.mtl\no one\nv 0 0 0 1 0 0\nv 1 0 0\r\nvn 0 0 1\nvt 0 0\n\
                    usemtl red\ns off\ng part\nl 1 2\nf 1 2 3\nv 0 1 0\n";
        let mesh = TriangleMesh::read_obj(text).unwrap();
        // The face came before its last vertex.
        assert_eq!(mesh.triangles, [[0, 1, 2]]);
        assert_eq!(mesh.positions, [Vec3::ZERO, Vec3::X, Vec3::Y]);
    }

    #[test]
    fn corners_in_the_same_place_are_joined() {
        let text = format!("{SQUARE}v 1 0 0\nv 1 1 0\nf 1 2 4\nf 5 6 4\nf 2 5 3\n");
        let mesh = TriangleMesh::read_obj(&text).unwrap();
        assert_eq!(
            mesh.positions,
            [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ONE.with_z(0.0)]
        );
        assert_eq!(mesh.triangles, [[0, 1, 2], [1, 3, 2]]);
    }

    #[test]
    fn what_is_wrong_is_said_with_its_line() {
        for (faces, error) in [
            ("", ReadMeshError::NoTriangles),
            ("f 1 2", ReadMeshError::Face(5)),
            ("f 1 2 x", ReadMeshError::Face(5)),
            ("f 0 1 2", ReadMeshError::Face(5)),
            ("f -5 1 2", ReadMeshError::Face(5)),
            ("f 1 2 3\nf 1 2 5\nf 1 2 3", ReadMeshError::MissingVertex(6)),
            ("v 1 2", ReadMeshError::Vertex(5)),
            ("v 1 nan 2", ReadMeshError::Vertex(5)),
        ] {
            assert_eq!(triangles(faces), Err(error), "{faces}");
        }
    }
}
