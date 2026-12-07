use std::fmt;

use bevy::{
    mesh::{Indices, PrimitiveTopology, VertexAttributeValues},
    prelude::*,
};
use distill_core::Triangle;

/// Why a mesh's triangles could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeshTrianglesError {
    UnsupportedTopology(PrimitiveTopology),
    MissingPositions,
    UnsupportedPositionFormat,
    IndexOutOfRange { index: usize, vertex_count: usize },
}

impl fmt::Display for MeshTrianglesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedTopology(topology) => {
                write!(f, "only triangle lists are supported, not {topology:?}")
            }
            Self::MissingPositions => write!(f, "the mesh has no vertex positions"),
            Self::UnsupportedPositionFormat => {
                write!(f, "vertex positions must be Float32x3")
            }
            Self::IndexOutOfRange {
                index,
                vertex_count,
            } => write!(
                f,
                "index {index} is out of range for {vertex_count} vertices"
            ),
        }
    }
}

impl std::error::Error for MeshTrianglesError {}

/// Reads the triangles of a triangle-list mesh, indexed or not.
pub fn mesh_triangles(mesh: &Mesh) -> Result<Vec<Triangle>, MeshTrianglesError> {
    let topology = mesh.primitive_topology();
    if topology != PrimitiveTopology::TriangleList {
        return Err(MeshTrianglesError::UnsupportedTopology(topology));
    }

    let positions = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(VertexAttributeValues::Float32x3(positions)) => positions,
        Some(_) => return Err(MeshTrianglesError::UnsupportedPositionFormat),
        None => return Err(MeshTrianglesError::MissingPositions),
    };

    let indices: Vec<usize> = match mesh.indices() {
        Some(Indices::U16(i)) => i.iter().map(|&v| v as usize).collect(),
        Some(Indices::U32(i)) => i.iter().map(|&v| v as usize).collect(),
        None => (0..positions.len()).collect(),
    };

    let vertex = |index: usize| {
        positions
            .get(index)
            .map(|&p| Vec3::from(p))
            .ok_or(MeshTrianglesError::IndexOutOfRange {
                index,
                vertex_count: positions.len(),
            })
    };

    indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&[a, b, c]| Ok(Triangle::new(vertex(a)?, vertex(b)?, vertex(c)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;

    fn mesh(topology: PrimitiveTopology) -> Mesh {
        Mesh::new(topology, RenderAssetUsages::default()).with_inserted_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
            ],
        )
    }

    #[test]
    fn reads_indexed_triangles() {
        let mesh = mesh(PrimitiveTopology::TriangleList)
            .with_inserted_indices(Indices::U16(vec![0, 1, 2, 2, 1, 3]));
        let triangles = mesh_triangles(&mesh).unwrap();
        assert_eq!(triangles.len(), 2);
        assert_eq!(triangles[1].c, Vec3::new(1.0, 1.0, 0.0));
    }

    #[test]
    fn reads_unindexed_triangles_and_ignores_a_partial_one() {
        // Four vertices: one whole triangle, one left over.
        let triangles = mesh_triangles(&mesh(PrimitiveTopology::TriangleList)).unwrap();
        assert_eq!(triangles.len(), 1);
    }

    #[test]
    fn rejects_other_topologies() {
        assert_eq!(
            mesh_triangles(&mesh(PrimitiveTopology::LineList)).unwrap_err(),
            MeshTrianglesError::UnsupportedTopology(PrimitiveTopology::LineList)
        );
    }

    #[test]
    fn rejects_out_of_range_indices() {
        let mesh = mesh(PrimitiveTopology::TriangleList)
            .with_inserted_indices(Indices::U32(vec![0, 1, 9]));
        assert_eq!(
            mesh_triangles(&mesh).unwrap_err(),
            MeshTrianglesError::IndexOutOfRange {
                index: 9,
                vertex_count: 4
            }
        );
    }

    #[test]
    fn rejects_meshes_without_positions() {
        let mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        assert_eq!(
            mesh_triangles(&mesh).unwrap_err(),
            MeshTrianglesError::MissingPositions
        );
    }
}
