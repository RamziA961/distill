//! What draws an exported mesh and its problems: the surface, with the wrong triangles and edges in a
//! bright colour on top, and a ring around each problem.

use std::collections::HashMap;

use bevy::{
    asset::{RenderAssetUsages, embedded_asset},
    camera::{
        primitives::{Aabb, MeshAabb},
        visibility::NoFrustumCulling,
    },
    light::NotShadowCaster,
    mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology},
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
};
use distill_core::TriangleMesh;

use super::problems::{Kind, Problem};

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "surface.wesl");
    embedded_asset!(app, "problem.wesl");
    embedded_asset!(app, "marker.wesl");
    app.add_plugins((
        MaterialPlugin::<SurfaceMaterial>::default(),
        MaterialPlugin::<ProblemMaterial>::default(),
        MaterialPlugin::<MarkerMaterial>::default(),
    ));
}

/// Shades each triangle by the way it faces, and draws its edges.
#[derive(Asset, AsBindGroup, Clone, Debug, TypePath)]
pub(super) struct SurfaceMaterial {
    /// 1 if the edges are drawn, or else 0.
    #[uniform(0)]
    pub(super) edges: f32,
    /// About how long an edge is, in the units of the mesh.
    #[uniform(0)]
    edge_length: f32,
}

impl Material for SurfaceMaterial {
    fn vertex_shader() -> ShaderRef {
        "embedded://distill/view/exported_view/surface.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://distill/view/exported_view/surface.wesl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    /// Draws the backs of triangles as well.
    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// Draws the triangles and edges that are wrong, in front of the surface that they lie in.
#[derive(Asset, AsBindGroup, Clone, Debug, TypePath)]
pub(super) struct ProblemMaterial {
    #[uniform(0)]
    color: LinearRgba,
}

impl Material for ProblemMaterial {
    fn vertex_shader() -> ShaderRef {
        "embedded://distill/view/exported_view/problem.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://distill/view/exported_view/problem.wesl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// Draws the rings around the problems.
#[derive(Asset, AsBindGroup, Clone, Debug, TypePath)]
pub(super) struct MarkerMaterial {
    #[uniform(0)]
    color: LinearRgba,
    /// The position, among the problems of its kind, of the one to stand out, or -1.
    #[uniform(0)]
    pub(super) picked: i32,
}

impl Material for MarkerMaterial {
    fn vertex_shader() -> ShaderRef {
        "embedded://distill/view/exported_view/marker.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://distill/view/exported_view/marker.wesl".into()
    }

    fn enable_prepass() -> bool {
        false
    }
}

/// The part of the drawing that marks the problems of one kind. It is hidden at first.
#[derive(Component)]
pub(super) struct Marks(pub(super) Kind);

/// The meshes to draw. Making them takes a while for a large mesh, so this is not done on the
/// window's thread.
pub(super) struct Drawing {
    surface: Mesh,
    /// The box around the surface, without which Bevy would look for it on the window's thread.
    bounds: Option<Aabb>,
    edge_length: f32,
    marks: Vec<(Kind, Marked)>,
}

/// What marks the problems of one kind.
struct Marked {
    /// Their triangles or edges.
    corners: Mesh,
    rings: Mesh,
}

impl Drawing {
    pub(super) fn new(mesh: &TriangleMesh, problems: &HashMap<Kind, Vec<Problem>>) -> Self {
        // The shader needs the three corners of a triangle after each other, so no two triangles
        // share a vertex.
        let triangles = mesh.iter_triangles();
        let corners: Vec<Vec3> = triangles.flat_map(|t| [t.a, t.b, t.c]).collect();
        let surface = empty(PrimitiveTopology::TriangleList)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, corners);
        let area: f32 = mesh
            .iter_triangles()
            .map(|t| t.area_normal().length())
            .sum();
        // In a grid of squares cut in two, the short edges are as long as the root of twice the area
        // of a triangle.
        let edge_length = (2.0 * area / mesh.triangles.len().max(1) as f32).sqrt();
        let marks = (problems.iter())
            .filter(|(_, problems)| !problems.is_empty())
            .map(|(kind, problems)| {
                let marked = Marked {
                    corners: corners_of(*kind, problems),
                    rings: rings(problems),
                };
                (*kind, marked)
            });
        Self {
            bounds: surface.get_aabb(),
            surface,
            edge_length,
            marks: marks.collect(),
        }
    }

    /// Adds what draws the mesh to the entity `parent`.
    pub(super) fn spawn(self, world: &mut World, parent: Entity) {
        let surface = add(world, self.surface);
        let shading = add(
            world,
            SurfaceMaterial {
                edges: 0.0,
                edge_length: self.edge_length,
            },
        );
        let mut surface = world.spawn((
            ChildOf(parent),
            Mesh3d(surface),
            MeshMaterial3d(shading),
            NotShadowCaster,
        ));
        if let Some(bounds) = self.bounds {
            surface.insert(bounds);
        }
        for (kind, marked) in self.marks {
            let color = LinearRgba::from_f32_array_no_alpha(kind.color());
            let corners = add(world, marked.corners);
            let bright = add(world, ProblemMaterial { color });
            let rings = add(world, marked.rings);
            let ring = add(world, MarkerMaterial { color, picked: -1 });
            let always = (NoFrustumCulling, NotShadowCaster);
            world.spawn((
                (
                    ChildOf(parent),
                    Marks(kind),
                    Transform::default(),
                    Visibility::Hidden,
                ),
                children![
                    (Mesh3d(corners), MeshMaterial3d(bright), always.clone()),
                    (Mesh3d(rings), MeshMaterial3d(ring), always),
                ],
            ));
        }
    }
}

fn add<A: Asset>(world: &mut World, asset: A) -> Handle<A> {
    world.resource_mut::<Assets<A>>().add(asset)
}

/// A mesh without vertices, which is only kept on the GPU once it is there.
fn empty(topology: PrimitiveTopology) -> Mesh {
    Mesh::new(topology, RenderAssetUsages::RENDER_WORLD)
}

/// The triangles or edges of `problems`, which are of this `kind`.
fn corners_of(kind: Kind, problems: &[Problem]) -> Mesh {
    let topology = match kind {
        Kind::Hole | Kind::Crowded | Kind::Turned => PrimitiveTopology::LineList,
        Kind::Fold | Kind::Sliver => PrimitiveTopology::TriangleList,
    };
    let corners = problems.iter().flat_map(|problem| &problem.corners);
    let corners: Vec<Vec3> = corners.copied().collect();
    empty(topology).with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, corners)
}

/// A square for each of `problems`, whose corners are all in its middle. The shader moves them apart.
fn rings(problems: &[Problem]) -> Mesh {
    const ACROSS: [[f32; 2]; 4] = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
    let centers: Vec<Vec3> = (problems.iter())
        .flat_map(|problem| [problem.center; 4])
        .collect();
    let across: Vec<[f32; 2]> = problems.iter().flat_map(|_| ACROSS).collect();
    let count = problems.len() as u32;
    let corners = (0..count).flat_map(|i| [0, 1, 2, 0, 2, 3].map(|corner| 4 * i + corner));
    empty(PrimitiveTopology::TriangleList)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, centers)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, across)
        .with_inserted_indices(Indices::U32(corners.collect()))
}
