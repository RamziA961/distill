//! The mesh the object was made from, drawn as it is in place of the result while asked for:
//! where one was, the other is, so going from one to the other shows what the steps changed.

use bevy::{
    camera::visibility::{RenderLayers, VisibilitySystems},
    pbr::wireframe::{Wireframe, WireframeColor},
    prelude::*,
};
use distill_bevy::{RaymarchRenderTarget, SectionPlane};

use crate::{camera::pointer::ViewPointerTaken, keymap::Action};

/// The mesh's colour and its edges', cooler than the result's to tell them apart.
const COLOR: Color = Color::srgb(0.42, 0.52, 0.66);
const EDGE_COLOR: Color = Color::srgb(0.2, 0.26, 0.35);

/// The render layer the window's camera draws. A render's camera draws others, so what is
/// taken off this one is still there for a render.
const WINDOW: usize = 0;

/// The open object's mesh, a child of the model's entity, which is not drawn itself.
#[derive(Component, Clone, Copy, Debug)]
pub struct SourceView {
    /// How long its longest side is, in model units.
    #[cfg_attr(not(feature = "remote"), allow(dead_code))]
    pub longest: f32,
}

/// Which of the mesh and the result the window shows.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShowSource {
    /// Whether the mesh is shown, rather than the result.
    pub on: bool,
    /// Whether the open object has a mesh.
    pub available: bool,
}

/// Whether the window shows the result, for what works on it in the view.
pub fn result_is_shown(show: Res<ShowSource>) -> bool {
    !show.on
}

/// What draws the source `mesh` of `model`, `longest` model units along its longest side.
pub fn source_view(
    model: Entity,
    mesh: Handle<Mesh>,
    longest: f32,
    materials: &mut Assets<StandardMaterial>,
) -> impl Bundle {
    (
        ChildOf(model),
        SourceView { longest },
        Mesh3d(mesh),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: COLOR,
            ..default()
        })),
        Wireframe,
        WireframeColor { color: EDGE_COLOR },
        Visibility::Hidden,
    )
}

/// Shows the source mesh in place of the result, or the result again.
pub struct SourceViewPlugin;

impl Plugin for SourceViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShowSource>()
            .add_systems(Update, toggle)
            .add_systems(
                PostUpdate,
                show_one.before(VisibilitySystems::VisibilityPropagate),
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
            // What had the pointer in the view, such as the section's handles, is gone.
            taken.0 = false;
        }
    }
}

/// What the window draws of the result.
type ResultParts = Or<(With<RaymarchRenderTarget>, With<SectionPlane>)>;

/// Has the window show the source mesh or the result, whichever [`ShowSource`] says; the
/// result if there is no mesh.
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

    /// An app with a result on a render's layer too, and with a source mesh if `meshed`.
    fn app(meshed: bool) -> (App, Entity) {
        let mut app = App::new();
        app.add_message::<Action>()
            .init_resource::<ViewPointerTaken>()
            .add_plugins(SourceViewPlugin);
        let model = app.world_mut().spawn_empty().id();
        let target = RaymarchRenderTarget {
            source_entity: model,
        };
        let layers = RenderLayers::from_layers(&[WINDOW, 2]);
        let result = app.world_mut().spawn((target, layers)).id();
        if meshed {
            let source = SourceView { longest: 1.0 };
            app.world_mut().spawn((source, Visibility::Hidden));
        }
        app.update();
        (app, result)
    }

    /// Asks for the other, and says whether the window shows the mesh and the result.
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
