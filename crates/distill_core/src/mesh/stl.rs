//! Reading STL, binary or text: triangles alone, each with corners of its own.

use glam::Vec3;
use rustc_hash::FxHashMap;

use super::{ReadMeshError, TriangleMesh, coordinates};

/// A binary file's header, whatever is in it, and the number of triangles after it.
const HEADER_BYTES: usize = 80;
const START_BYTES: usize = HEADER_BYTES + 4;
/// A triangle: its normal, its three corners and two bytes with no set meaning.
const TRIANGLE_BYTES: usize = 50;

impl TriangleMesh {
    /// Reads the mesh in an STL file's `bytes`. Corners in exactly the same place become one
    /// vertex, so triangles that met in the file share their edges; a triangle left with
    /// fewer than three corners has no area and is dropped.
    pub fn read_stl(bytes: &[u8]) -> Result<Self, ReadMeshError> {
        let corners = match binary_triangles(bytes) {
            Some(triangles) => binary_corners(triangles?)?,
            None => text_corners(&String::from_utf8_lossy(bytes))?,
        };
        let mesh = joined(&corners);
        if mesh.is_empty() {
            return Err(ReadMeshError::NoTriangles);
        }
        Ok(mesh)
    }
}

/// The triangles of a binary file, or `None` for a text one. Binary files may start with
/// `solid` too, as text ones do, so the size they give themselves goes first.
fn binary_triangles(bytes: &[u8]) -> Option<Result<&[u8], ReadMeshError>> {
    let first = bytes.trim_ascii_start().get(..5);
    let is_text = first.is_some_and(|word| word.eq_ignore_ascii_case(b"solid"));
    let Some((start, rest)) = bytes.split_first_chunk::<START_BYTES>() else {
        return (!is_text).then_some(Err(ReadMeshError::CutShort));
    };
    let [.., a, b, c, d] = *start;
    let size = u32::from_le_bytes([a, b, c, d]) as usize * TRIANGLE_BYTES;
    if is_text && rest.len() != size {
        return None;
    }
    // Some programs write more after the triangles.
    Some(rest.get(..size).ok_or(ReadMeshError::CutShort))
}

fn binary_corners(triangles: &[u8]) -> Result<Vec<[Vec3; 3]>, ReadMeshError> {
    let (triangles, _) = triangles.as_chunks::<TRIANGLE_BYTES>();
    triangles
        .iter()
        .zip(1..)
        .map(|(triangle, number)| {
            let (floats, _) = triangle.as_chunks::<4>();
            let float = |i: usize| f32::from_le_bytes(floats[i]);
            // The normal is first; the corners' order says as much.
            let corners = [3, 6, 9].map(|i| Vec3::new(float(i), float(i + 1), float(i + 2)));
            let finite = corners.iter().all(|corner| corner.is_finite());
            finite
                .then_some(corners)
                .ok_or(ReadMeshError::Triangle(number))
        })
        .collect()
}

fn text_corners(text: &str) -> Result<Vec<[Vec3; 3]>, ReadMeshError> {
    let mut triangles = Vec::new();
    let mut corners = Vec::new();
    for (line, number) in text.lines().zip(1..) {
        let mut words = line.split_whitespace();
        let Some(word) = words.next() else {
            continue;
        };
        if word.eq_ignore_ascii_case("vertex") {
            corners.push(coordinates(&mut words).ok_or(ReadMeshError::Vertex(number))?);
        } else if word.eq_ignore_ascii_case("endloop") {
            let triangle = <[Vec3; 3]>::try_from(std::mem::take(&mut corners));
            triangles.push(triangle.map_err(|_| ReadMeshError::Face(number))?);
        }
    }
    if corners.is_empty() {
        Ok(triangles)
    } else {
        Err(ReadMeshError::CutShort)
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A tetrahedron: four triangles, whose twelve corners are four vertices.
    fn tetrahedron() -> TriangleMesh {
        TriangleMesh {
            positions: vec![Vec3::ZERO, Vec3::Y, Vec3::X, Vec3::Z],
            triangles: vec![[0, 1, 2], [0, 2, 3], [0, 3, 1], [2, 1, 3]],
        }
    }

    fn binary(mesh: &TriangleMesh) -> Vec<u8> {
        let mut bytes = Vec::new();
        mesh.write_stl(&mut bytes).unwrap();
        bytes
    }

    fn text(mesh: &TriangleMesh) -> String {
        let facets = mesh.iter_triangles().map(|t| {
            let vertices = [t.a, t.b, t.c].map(|v| format!("  vertex {} {} {}\n", v.x, v.y, v.z));
            let vertices = vertices.concat();
            format!("facet normal 0 0 0\n outer loop\n{vertices} endloop\nendfacet\n")
        });
        let facets: String = facets.collect();
        format!("solid vertex of a shape\n{facets}endsolid\n")
    }

    #[test]
    fn a_binary_file_reads_back_with_its_corners_joined() {
        assert_eq!(
            TriangleMesh::read_stl(&binary(&tetrahedron())),
            Ok(tetrahedron())
        );
    }

    #[test]
    fn a_text_file_reads_the_same() {
        let text = text(&tetrahedron());
        assert_eq!(TriangleMesh::read_stl(text.as_bytes()), Ok(tetrahedron()));
        let shouted = text.to_uppercase();
        assert_eq!(
            TriangleMesh::read_stl(shouted.as_bytes()),
            Ok(tetrahedron())
        );
    }

    #[test]
    fn a_binary_file_may_start_as_a_text_one_and_end_with_more() {
        let mut bytes = binary(&tetrahedron());
        bytes[..5].copy_from_slice(b"solid");
        assert_eq!(TriangleMesh::read_stl(&bytes), Ok(tetrahedron()));
        let mut bytes = binary(&tetrahedron());
        bytes.extend(b"more");
        assert_eq!(TriangleMesh::read_stl(&bytes), Ok(tetrahedron()));
    }

    #[test]
    fn zeros_of_either_sign_are_one_place_and_no_area_is_no_triangle() {
        let mesh = joined(&[
            [Vec3::ZERO, Vec3::X, Vec3::Y],
            [-Vec3::ZERO, Vec3::Y, Vec3::Z],
            [Vec3::X, Vec3::X, Vec3::Y],
        ]);
        assert_eq!(mesh.positions.len(), 4);
        assert_eq!(mesh.triangles, [[0, 1, 2], [0, 2, 3]]);
    }

    #[test]
    fn a_file_cut_short_or_broken_is_refused() {
        let whole = binary(&tetrahedron());
        let read = |bytes: &[u8]| TriangleMesh::read_stl(bytes).unwrap_err();
        assert_eq!(read(b""), ReadMeshError::CutShort);
        assert_eq!(read(&whole[..200]), ReadMeshError::CutShort);
        assert_eq!(read(&whole[..40]), ReadMeshError::CutShort);
        assert_eq!(read(&[0; START_BYTES]), ReadMeshError::NoTriangles);
        let mut broken = whole;
        // The second triangle's first corner.
        let at = START_BYTES + TRIANGLE_BYTES + 12;
        broken[at..at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(read(&broken), ReadMeshError::Triangle(2));

        let text = text(&tetrahedron());
        let cut = text.find("  vertex 0 1 0").unwrap();
        assert_eq!(read(&text.as_bytes()[..cut]), ReadMeshError::CutShort);
        let missing = text.replacen("  vertex 0 0 0\n", "", 1);
        assert_eq!(read(missing.as_bytes()), ReadMeshError::Face(6));
        let garbled = text.replacen("vertex 0 0 0", "vertex 0 0", 1);
        assert_eq!(read(garbled.as_bytes()), ReadMeshError::Vertex(4));
        assert_eq!(read(b"solid nothing\nendsolid"), ReadMeshError::NoTriangles);
    }
}
