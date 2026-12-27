//! Writes glTF 2.0 as a single binary file, a `.glb`, with positions and triangles only.

use std::io::{self, Write};

use glam::Vec3;
use serde_json::json;

use super::TriangleMesh;

/// The number types that an accessor can hold.
const UNSIGNED_INT: u32 = 5125;
const FLOAT: u32 = 5126;

/// The size of the file's header: `glTF`, the version and the file's length.
const HEADER_BYTES: usize = 12;
/// The size of each chunk's header: its length and its kind.
const CHUNK_BYTES: usize = 8;

impl TriangleMesh {
    /// Writes the mesh as a `.glb` with one scene, in which a single node holds the mesh. Every
    /// number is written exactly.
    pub fn write_glb(&self, mut out: impl Write) -> io::Result<()> {
        let indices: &[u8] = bytemuck::cast_slice(&self.triangles);
        let positions: Vec<[f32; 3]> = self.positions.iter().map(Vec3::to_array).collect();
        let positions: &[u8] = bytemuck::cast_slice(&positions);
        let binary = indices.len() + positions.len();

        // The format requires the box around the positions.
        let (min, max) = (self.positions.iter())
            .map(|&p| (p, p))
            .reduce(|(min, max), (p, _)| (min.min(p), max.max(p)))
            .unwrap_or_default();
        let json = json!({
            "asset": { "version": "2.0", "generator": "distill" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "mesh": 0 }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 1 }, "indices": 0 }] }],
            "accessors": [
                {
                    "bufferView": 0,
                    "componentType": UNSIGNED_INT,
                    "count": self.triangles.len() * 3,
                    "type": "SCALAR",
                },
                {
                    "bufferView": 1,
                    "componentType": FLOAT,
                    "count": self.positions.len(),
                    "type": "VEC3",
                    "min": min.to_array(),
                    "max": max.to_array(),
                },
            ],
            "bufferViews": [
                { "buffer": 0, "byteLength": indices.len() },
                { "buffer": 0, "byteOffset": indices.len(), "byteLength": positions.len() },
            ],
            "buffers": [{ "byteLength": binary }],
        });
        let mut json = json.to_string().into_bytes();
        // The length of a chunk must be a multiple of four bytes.
        json.resize(json.len().next_multiple_of(4), b' ');

        let number = |bytes: usize| {
            u32::try_from(bytes)
                .map(u32::to_le_bytes)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too many triangles"))
        };
        let length = HEADER_BYTES + CHUNK_BYTES + json.len() + CHUNK_BYTES + binary;
        out.write_all(b"glTF")?;
        out.write_all(&2u32.to_le_bytes())?;
        out.write_all(&number(length)?)?;
        out.write_all(&number(json.len())?)?;
        out.write_all(b"JSON")?;
        out.write_all(&json)?;
        out.write_all(&number(binary)?)?;
        out.write_all(b"BIN\0")?;
        out.write_all(indices)?;
        out.write_all(positions)?;
        out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mesh_reads_back_exactly() {
        let mesh = TriangleMesh {
            positions: vec![
                Vec3::ZERO,
                Vec3::new(0.1, -2.5e-7, 3.0e9),
                Vec3::Y,
                Vec3::new(-0.0, f32::MIN_POSITIVE, 1.0 / 3.0),
            ],
            triangles: vec![[0, 1, 2], [2, 1, 3]],
        };
        let mut glb = Vec::new();
        mesh.write_glb(&mut glb).unwrap();
        let length = u32::from_le_bytes(glb[8..12].try_into().unwrap());
        assert_eq!(length as usize, glb.len());
        let read = TriangleMesh::read_gltf(&glb, |_| unreachable!()).unwrap();
        assert_eq!(read, mesh);
    }
}
