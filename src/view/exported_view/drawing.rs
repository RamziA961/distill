//! What draws an exported mesh or solid and its problems: the surface with its edges, the wrong
//! triangles and edges in a bright colour on top, and a ring around each problem.

use bevy::{
    asset::{RenderAssetUsages, embedded_asset},
    camera::{
        primitives::{Aabb, MeshAabb},
        visibility::NoFrustumCulling,
    },
    light::NotShadowCaster,
    math::DVec3,
    mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology},
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
};
use distill_core::TriangleMesh;

use super::problems::{Kind, Problem, corners};
use crate::view::triangles::{TriangleMaterial, WithoutEdges};

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "overlay.wesl");
    embedded_asset!(app, "marker.wesl");
    app.add_plugins((
        MaterialPlugin::<OverlayMaterial>::default(),
        MaterialPlugin::<MarkerMaterial>::default(),
    ));
}

/// The colour of the mesh.
const COLOR: LinearRgba = LinearRgba::rgb(0.42, 0.47, 0.5);

/// The colour of the edges of a solid.
const OUTLINE: LinearRgba = LinearRgba::rgb(0.01, 0.013, 0.018);

/// Draws triangles and lines in one colour, in front of the surface that they lie in. These are the
/// edges of a solid, a face that the user has chosen, and whatever is wrong.
#[derive(Asset, AsBindGroup, Clone, Debug, TypePath)]
pub(super) struct OverlayMaterial {
    #[uniform(0)]
    pub(super) color: LinearRgba,
}

impl Material for OverlayMaterial {
    fn vertex_shader() -> ShaderRef {
        "embedded://distill/view/exported_view/overlay.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://distill/view/exported_view/overlay.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        match self.color.alpha < 1.0 {
            true => AlphaMode::Blend,
            false => AlphaMode::Opaque,
        }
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

/// The lines that are drawn on the surface.
pub(super) enum Lines {
    /// The edges of its triangles, if the user wants them. Their usual length is `edge_length`.
    Triangles { edge_length: f32 },
    /// These, which are the edges of a solid. Its triangles mean nothing.
    Outline(Vec<[DVec3; 2]>),
}

/// The meshes to draw. Making them takes a while for a large mesh, so this is done in
/// the background.
pub(super) struct Drawing {
    surface: Mesh,
    /// The box around the surface, without which Bevy would look for it on the window's thread.
    bounds: Option<Aabb>,
    lines: Lines,
    marks: Vec<(Kind, Marked)>,
}

/// What marks the problems of one kind.
struct Marked {
    /// Their triangles or edges, if they are more than points.
    corners: Option<Mesh>,
    rings: Mesh,
}

impl Drawing {
    /// Draws `mesh` with these `lines`, and marks its `problems`.
    pub(super) fn new(
        mesh: &TriangleMesh,
        problems: &[(Kind, Vec<Problem>)],
        lines: Lines,
    ) -> Self {
        // The shader needs the three corners of a triangle after each other, so no two triangles
        // share a vertex.
        let corners = corners(mesh.iter_triangles());
        let surface = empty(PrimitiveTopology::TriangleList)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, corners);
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
            lines,
            marks: marks.collect(),
        }
    }

    /// Adds what draws the mesh to the entity `parent`.
    pub(super) fn spawn(self, world: &mut World, parent: Entity) {
        let surface = add(world, self.surface);
        let edge_length = match self.lines {
            Lines::Triangles { edge_length } => edge_length,
            Lines::Outline(_) => 0.0,
        };
        let shading = add(world, TriangleMaterial::new(COLOR, edge_length));
        let mut surface = world.spawn((
            ChildOf(parent),
            Mesh3d(surface),
            MeshMaterial3d(shading),
            NotShadowCaster,
        ));
        if let Some(bounds) = self.bounds {
            surface.insert(bounds);
        }
        if let Lines::Outline(lines) = self.lines {
            surface.insert(WithoutEdges);
            let ends = lines.iter().flatten().map(|end| end.as_vec3()).collect();
            if let Some(outline) = overlay(PrimitiveTopology::LineList, ends) {
                draw_over(world, parent, outline, OUTLINE);
            }
        }
        for (kind, marked) in self.marks {
            let color = LinearRgba::from_f32_array_no_alpha(kind.color());
            let rings = add(world, marked.rings);
            let ring = add(world, MarkerMaterial { color, picked: -1 });
            let marks = (Marks(kind), Transform::default(), Visibility::Hidden);
            let marks = world.spawn((ChildOf(parent), marks)).id();
            world.spawn((
                ChildOf(marks),
                Mesh3d(rings),
                MeshMaterial3d(ring),
                NoFrustumCulling,
                NotShadowCaster,
            ));
            if let Some(corners) = marked.corners {
                draw_over(world, marks, corners, color.with_alpha(kind.opacity()));
            }
        }
    }
}

/// Draws `mesh` in one `color` over the surface, as a child of `parent`. [`triangles_over`] makes such a
/// mesh.
pub(super) fn draw_over(
    world: &mut World,
    parent: Entity,
    mesh: Mesh,
    color: LinearRgba,
) -> EntityWorldMut<'_> {
    let mesh = Mesh3d(add(world, mesh));
    let material = MeshMaterial3d(add(world, OverlayMaterial { color }));
    world.spawn((
        ChildOf(parent),
        mesh,
        material,
        NoFrustumCulling,
        NotShadowCaster,
    ))
}

/// The triangles with these `corners`, or `None` if there are none.
pub(super) fn triangles_over(corners: Vec<Vec3>) -> Option<Mesh> {
    overlay(PrimitiveTopology::TriangleList, corners)
}

fn add<A: Asset>(world: &mut World, asset: A) -> Handle<A> {
    world.resource_mut::<Assets<A>>().add(asset)
}

/// A mesh without vertices, which is only kept on the GPU once it is there.
fn empty(topology: PrimitiveTopology) -> Mesh {
    Mesh::new(topology, RenderAssetUsages::RENDER_WORLD)
}

/// The triangles or edges of `problems`, which are of this `kind`. There are none if they are points.
fn corners_of(kind: Kind, problems: &[Problem]) -> Option<Mesh> {
    let topology = match kind {
        Kind::Hole | Kind::Crowded | Kind::Turned => PrimitiveTopology::LineList,
        Kind::Crossing | Kind::Fold | Kind::Sliver | Kind::InSolid(_) => {
            PrimitiveTopology::TriangleList
        }
    };
    let corners = problems.iter().flat_map(|problem| &problem.corners);
    overlay(topology, corners.copied().collect())
}

/// Triangles or lines for an [`OverlayMaterial`], or `None` if there are none.
fn overlay(topology: PrimitiveTopology, corners: Vec<Vec3>) -> Option<Mesh> {
    (!corners.is_empty())
        .then(|| empty(topology).with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, corners))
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
