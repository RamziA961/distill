//! How the 3D view draws a mesh so that its triangles can be told apart: each has one shade, and its
//! edges can be drawn over it. The exported mesh and the source mesh both look like this.

use bevy::{
    asset::embedded_asset,
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
};
use distill_core::Triangle;

use crate::view::mode::ShowMode;

/// Whether the edges of the triangles are drawn, in every mode that shows a mesh for its own sake.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShowEdges(pub bool);

/// Allows drawing meshes with a [`TriangleMaterial`].
pub struct TrianglesPlugin;

impl Plugin for TrianglesPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "triangles.wesl");
        app.add_plugins(MaterialPlugin::<TriangleMaterial>::default())
            .insert_resource(ShowEdges(true))
            .add_systems(PostUpdate, show_edges.after(ShowMode));
    }
}

/// Keeps the edges of this mesh's triangles out of the view, whatever [`ShowEdges`] says. This is for a
/// mesh that stands for something else, whose triangles mean nothing.
#[derive(Component)]
pub(super) struct WithoutEdges;

/// Draws the triangles of a mesh and their edges. The mesh has no indices: the three corners of each
/// triangle follow each other.
#[derive(Asset, AsBindGroup, Clone, Debug, TypePath)]
pub(super) struct TriangleMaterial {
    #[uniform(0)]
    color: LinearRgba,
    /// 1 if the edges are drawn, or else 0.
    #[uniform(0)]
    edges: f32,
    #[uniform(0)]
    edge_length: f32,
}

impl TriangleMaterial {
    /// Draws the outside of the mesh in this `color`. The `edge_length` is that of [`usual_edge`].
    pub(super) fn new(color: LinearRgba, edge_length: f32) -> Self {
        Self {
            color,
            edges: 0.0,
            edge_length,
        }
    }
}

impl Material for TriangleMaterial {
    fn vertex_shader() -> ShaderRef {
        "embedded://distill/view/triangles.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://distill/view/triangles.wesl".into()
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

/// About how long the edges of `triangles` are, in their own units.
pub(super) fn usual_edge(triangles: impl Iterator<Item = Triangle>) -> f32 {
    let (count, area) = triangles.fold((0_u32, 0.0), |(count, area), triangle| {
        (count + 1, area + f64::from(triangle.area_normal().length()))
    });
    // In a grid of squares cut in two, the short edges are as long as the root of twice the area of a
    // triangle.
    (2.0 * area / f64::from(count.max(1))).sqrt() as f32
}

fn show_edges(
    show: Res<ShowEdges>,
    meshes: Query<&MeshMaterial3d<TriangleMaterial>, Without<WithoutEdges>>,
    mut materials: ResMut<Assets<TriangleMaterial>>,
) {
    let edges = f32::from(u8::from(show.0));
    for MeshMaterial3d(material) in &meshes {
        if let Some(mut material) = materials.get_mut(material)
            && material.edges != edges
        {
            material.edges = edges;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usual_edge_is_the_side_of_the_squares_of_a_grid() {
        let [a, b, c, d] =
            [Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y].map(|p| 3.0 * p);
        let square = [Triangle::new(a, b, c), Triangle::new(a, c, d)];
        assert_eq!(usual_edge(square.into_iter()), 3.0);
        assert_eq!(usual_edge(std::iter::empty()), 0.0);
    }

    #[test]
    fn the_edges_of_every_mesh_follow_the_switch_except_those_without() {
        let mut app = App::new();
        app.init_resource::<Assets<TriangleMaterial>>()
            .insert_resource(ShowEdges(true))
            .add_systems(Update, show_edges);
        let mut materials = app.world_mut().resource_mut::<Assets<TriangleMaterial>>();
        let material = materials.add(TriangleMaterial::new(LinearRgba::WHITE, 1.0));
        let without = materials.add(TriangleMaterial::new(LinearRgba::WHITE, 1.0));
        app.world_mut().spawn(MeshMaterial3d(material.clone()));
        (app.world_mut()).spawn((MeshMaterial3d(without.clone()), WithoutEdges));
        for (on, edges) in [(true, 1.0), (false, 0.0)] {
            app.insert_resource(ShowEdges(on));
            app.update();
            let materials = app.world().resource::<Assets<TriangleMaterial>>();
            assert_eq!(materials.get(&material).unwrap().edges, edges);
            assert_eq!(materials.get(&without).unwrap().edges, 0.0);
        }
    }
}
