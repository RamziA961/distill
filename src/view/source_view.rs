//! The mesh that the object was made from, drawn unchanged in place of the result while the user
//! asks for it. Both are in the same place, so switching between them shows what the steps
//! changed.

use bevy::{camera::primitives::MeshAabb, light::NotShadowCaster, prelude::*};
use distill_bevy::{SdfPipeline, VoxelizeTargetMarker};
use distill_core::Triangle;

use crate::view::{
    mode::{Mode, ShowMode, ShownIn},
    triangles::{TriangleMaterial, usual_edge},
};

/// The colour of the mesh. It is cooler than that of the result, so that the two can be told
/// apart.
const COLOR: LinearRgba = LinearRgba::rgb(0.27, 0.4, 0.62);

/// The mesh of the open object. This is a child of the model's entity, which is not drawn
/// itself.
#[derive(Component, Clone, Copy, Debug)]
pub struct SourceView {
    /// The length of its longest side, in model units.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub longest: f32,
}

/// A model that has just been opened.
type NewModel = (Added<VoxelizeTargetMarker>, With<SdfPipeline>);

/// Adds the source mesh to a model that was made from one.
fn add_source(
    mut commands: Commands,
    models: Query<(Entity, &Mesh3d), NewModel>,
    meshes: Res<Assets<Mesh>>,
    mut materials: ResMut<Assets<TriangleMaterial>>,
) {
    for (model, mesh) in &models {
        let drawn = meshes.get(mesh);
        let bounds = drawn.and_then(MeshAabb::get_aabb);
        let triangles = drawn.and_then(|mesh| mesh.triangles().ok());
        let triangles = triangles.into_iter().flatten().map(|triangle| {
            let [a, b, c] = triangle.vertices;
            Triangle::new(a, b, c)
        });
        commands.spawn((
            ChildOf(model),
            SourceView {
                longest: bounds.map_or(0.0, |bounds| 2.0 * bounds.half_extents.max_element()),
            },
            mesh.clone(),
            MeshMaterial3d(materials.add(TriangleMaterial::new(COLOR, usual_edge(triangles)))),
            NotShadowCaster,
            ShownIn(Mode::Source),
        ));
    }
}

/// Adds the source mesh to each model that is opened.
pub struct SourceViewPlugin;

impl Plugin for SourceViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            add_source
                .before(ShowMode)
                .before(TransformSystems::Propagate),
        );
    }
}

#[cfg(test)]
mod tests {
    use bevy::camera::visibility::RenderLayers;
    use distill_bevy::RaymarchRenderTarget;

    use super::*;
    use crate::{
        action::Action,
        view::{
            camera::pointer::ViewPointerTaken,
            mode::{ModePlugin, WINDOW},
        },
    };

    /// An app with a result that is also on the layer of a render. If `meshed` is set, the model
    /// was made from a mesh.
    fn app(meshed: bool) -> (App, Entity) {
        let mut app = App::new();
        app.add_message::<Action>()
            .init_resource::<ViewPointerTaken>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<TriangleMaterial>>()
            .add_plugins((ModePlugin, SourceViewPlugin));
        let pipeline = SdfPipeline::new(Handle::default());
        let model = (app.world_mut())
            .spawn((VoxelizeTargetMarker, pipeline, Visibility::Hidden))
            .id();
        let target = RaymarchRenderTarget {
            source_entity: model,
        };
        let layers = RenderLayers::from_layers(&[WINDOW, 2]);
        let result = app.world_mut().spawn((target, layers)).id();
        if meshed {
            let mesh =
                (app.world_mut().resource_mut::<Assets<Mesh>>()).add(Cuboid::new(1.0, 3.0, 2.0));
            app.world_mut().entity_mut(model).insert(Mesh3d(mesh));
        }
        app.update();
        (app, result)
    }

    /// Switches between the two. Returns whether the window then shows the mesh, and whether it
    /// shows the result.
    fn press(app: &mut App, result: Entity) -> (bool, bool) {
        app.world_mut().write_message(Action::ShowSource);
        app.update();
        let layers = app.world().get::<RenderLayers>(result).unwrap().clone();
        assert!(
            layers.intersects(&RenderLayers::layer(2)),
            "a render sees it"
        );
        let mut sources = (app.world_mut()).query_filtered::<&Visibility, With<SourceView>>();
        let mesh = (sources.iter(app.world())).any(|shown| *shown == Visibility::Visible);
        (mesh, layers.intersects(&RenderLayers::layer(WINDOW)))
    }

    #[test]
    fn a_model_made_from_a_mesh_gets_a_source_as_long_as_it() {
        let (mut app, _) = app(true);
        let mut sources = app.world_mut().query::<(&SourceView, &ChildOf)>();
        let (source, _) = sources.single(app.world()).unwrap();
        assert_eq!(source.longest, 3.0);
    }

    #[test]
    fn the_mesh_and_the_result_take_turns() {
        let (mut app, result) = app(true);
        assert_eq!(press(&mut app, result), (true, false));
        assert_eq!(press(&mut app, result), (false, true));
    }

    #[test]
    fn without_a_mesh_the_result_stays() {
        let (mut app, result) = app(false);
        assert_eq!(press(&mut app, result), (false, true));
    }
}
