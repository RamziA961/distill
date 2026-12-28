//! The mesh that the object was made from, drawn unchanged in place of the result while the user
//! asks for it. Both are in the same place, so switching between them shows what the steps
//! changed.

use bevy::{
    camera::{
        primitives::MeshAabb,
        visibility::{RenderLayers, VisibilitySystems},
    },
    pbr::wireframe::{Wireframe, WireframeColor},
    prelude::*,
};
use distill_bevy::{RaymarchRenderTarget, SdfPipeline, SectionPlane, VoxelizeTargetMarker};

use crate::{action::Action, view::camera::pointer::ViewPointerTaken};

/// The colours of the mesh and of its edges. They are cooler than that of the result, so that
/// the two can be told apart.
const COLOR: Color = Color::srgb(0.42, 0.52, 0.66);
const EDGE_COLOR: Color = Color::srgb(0.2, 0.26, 0.35);

/// The render layer that the window's camera draws. The camera of a render draws other layers,
/// so what is removed from this one is still there for a render.
const WINDOW: usize = 0;

/// The mesh of the open object. This is a child of the model's entity, which is not drawn
/// itself.
#[derive(Component, Clone, Copy, Debug)]
pub struct SourceView {
    /// The length of its longest side, in model units.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub longest: f32,
}

/// Whether the window shows the mesh or the result.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShowSource {
    /// Whether the mesh is shown, as opposed to the result.
    pub on: bool,
    /// Whether the open object has a mesh.
    pub available: bool,
}

/// Whether the window shows the result. This is a condition for everything that works on the
/// result in the view.
pub fn result_is_shown(show: Res<ShowSource>) -> bool {
    !show.on
}

/// A model that has just been opened.
type NewModel = (Added<VoxelizeTargetMarker>, With<SdfPipeline>);

/// Adds the source mesh to a model that was made from one.
fn add_source(
    mut commands: Commands,
    models: Query<(Entity, &Mesh3d), NewModel>,
    meshes: Res<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for (model, mesh) in &models {
        let bounds = meshes.get(mesh).and_then(MeshAabb::get_aabb);
        commands.spawn((
            ChildOf(model),
            SourceView {
                longest: bounds.map_or(0.0, |bounds| 2.0 * bounds.half_extents.max_element()),
            },
            mesh.clone(),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: COLOR,
                ..default()
            })),
            Wireframe,
            WireframeColor { color: EDGE_COLOR },
            Visibility::Hidden,
        ));
    }
}

/// Adds the source mesh to each model that is opened, and allows showing it in place of the
/// result.
pub struct SourceViewPlugin;

impl Plugin for SourceViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShowSource>()
            .add_systems(Update, toggle)
            .add_systems(
                PostUpdate,
                (add_source, show_one)
                    .chain()
                    .before(TransformSystems::Propagate)
                    .before(VisibilitySystems::VisibilityPropagate),
            );
    }
}

fn toggle(
    mut actions: MessageReader<Action>,
    mut show: ResMut<ShowSource>,
    mut taken: ResMut<ViewPointerTaken>,
) {
    for action in actions.read() {
        if *action == Action::ShowSource {
            show.on = !show.on && show.available;
            // Whatever was using the pointer in the view, such as the section's handles, is
            // gone.
            taken.0 = false;
        }
    }
}

/// The parts of the result that the window draws.
type ResultParts = Or<(With<RaymarchRenderTarget>, With<SectionPlane>)>;

/// Makes the window show either the source mesh or the result, according to [`ShowSource`]. If
/// there is no mesh, the result is shown.
fn show_one(
    mut commands: Commands,
    mut show: ResMut<ShowSource>,
    mut sources: Query<&mut Visibility, With<SourceView>>,
    results: Query<(Entity, Option<&RenderLayers>), ResultParts>,
) {
    let available = !sources.is_empty();
    show.set_if_neq(ShowSource {
        on: show.on && available,
        available,
    });
    for mut visibility in &mut sources {
        visibility.set_if_neq(match show.on {
            true => Visibility::Visible,
            false => Visibility::Hidden,
        });
    }
    for (entity, layers) in &results {
        let layers = layers.cloned().unwrap_or_default();
        let wanted = match show.on {
            true => layers.clone().without(WINDOW),
            false => layers.clone().with(WINDOW),
        };
        if layers != wanted {
            commands.entity(entity).insert(wanted);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An app with a result that is also on the layer of a render. If `meshed` is set, the model
    /// was made from a mesh.
    fn app(meshed: bool) -> (App, Entity) {
        let mut app = App::new();
        app.add_message::<Action>()
            .init_resource::<ViewPointerTaken>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_plugins(SourceViewPlugin);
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
