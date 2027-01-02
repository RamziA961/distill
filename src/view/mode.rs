//! What the user is working with in the 3D view: the field that the steps made, the mesh or the solid
//! that an export makes of it, or the mesh that the object was made from. Each is a mode with tools of
//! its own. All are in the same place, so switching between them shows how they differ.

use bevy::{
    camera::visibility::{RenderLayers, VisibilitySystems},
    ecs::system::SystemParam,
    prelude::*,
};
use bevy_egui::EguiPostUpdateSet;
use distill_bevy::{GridOutline, RaymarchRenderTarget, SdfPipeline, SectionPlane};

use crate::{action::Action, view::camera::pointer::ViewPointerTaken};

/// The render layer that the window's camera draws. The camera of a render draws other layers,
/// so what is removed from this one is still there for a render.
pub(super) const WINDOW: usize = 0;

/// Whether there is a mode for the solid. It cannot be exported yet.
pub const OFFERS_SOLID: bool = cfg!(feature = "distill-dev");

/// The mode of the 3D view. The toolbar has the tools of this mode only.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The distance field that the steps made.
    #[default]
    Field,
    /// The mesh that an export would write.
    Mesh,
    /// The solid with true faces that CAD programs need, or what is in its way.
    Solid,
    /// The mesh that the object was made from.
    Source,
}

/// Whether the mode for the field is on. This is a condition for everything that works on the field
/// in the view.
pub fn in_field_mode(mode: Res<Mode>) -> bool {
    *mode == Mode::Field
}

/// Marks what is only drawn in one mode, in place of the field.
#[derive(Component, Clone, Copy, Debug)]
#[require(Visibility::Hidden)]
pub struct ShownIn(pub Mode);

/// Says which modes the open object has.
#[derive(SystemParam)]
pub struct Modes<'w, 's> {
    models: Query<'w, 's, (), With<SdfPipeline>>,
    parts: Query<'w, 's, &'static ShownIn>,
}

impl Modes<'_, '_> {
    /// Whether the view can be in this `mode`.
    pub fn has(&self, mode: Mode) -> bool {
        match mode {
            Mode::Field => true,
            // These are only made once the mode is on.
            Mode::Mesh => !self.models.is_empty(),
            Mode::Solid => OFFERS_SOLID && !self.models.is_empty(),
            Mode::Source => self.parts.iter().any(|part| part.0 == mode),
        }
    }
}

/// Shows what belongs to the mode in the window, and hides the rest. It runs in `PostUpdate`, before
/// the toolbar. If the user chooses another mode there, the next frame first prepares what that shows.
#[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ShowMode;

/// Lets the user switch between the modes, and makes the window show the one that is on.
pub struct ModePlugin;

impl Plugin for ModePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Mode>()
            .add_systems(Update, toggle_source)
            .add_systems(
                PostUpdate,
                (
                    leave_empty_mode,
                    (show_parts, hide_field),
                    let_go_of_pointer.run_if(resource_changed::<Mode>),
                )
                    .chain()
                    .in_set(ShowMode)
                    .before(EguiPostUpdateSet::EndPass)
                    .before(VisibilitySystems::VisibilityPropagate),
            );
    }
}

fn toggle_source(mut actions: MessageReader<Action>, mut mode: ResMut<Mode>, modes: Modes) {
    for action in actions.read() {
        if *action == Action::ShowSource && modes.has(Mode::Source) {
            *mode = match *mode {
                Mode::Source => Mode::Field,
                _ => Mode::Source,
            };
        }
    }
}

/// Goes back to the field if the object that is open now does not have the mode.
fn leave_empty_mode(mut mode: ResMut<Mode>, modes: Modes) {
    if !modes.has(*mode) {
        *mode = Mode::Field;
    }
}

fn show_parts(mode: Res<Mode>, mut parts: Query<(&ShownIn, &mut Visibility)>) {
    for (part, mut visibility) in &mut parts {
        visibility.set_if_neq(match part.0 == *mode {
            // The entity of the model, which these are children of, is hidden.
            true => Visibility::Visible,
            false => Visibility::Hidden,
        });
    }
}

/// What the window draws of the field.
type FieldParts = Or<(
    With<RaymarchRenderTarget>,
    With<GridOutline>,
    With<SectionPlane>,
)>;

/// Takes the field out of the window once another mode has something to show in its place, so that the
/// view is not empty for a moment in between. A render can always draw it.
fn hide_field(
    mut commands: Commands,
    mode: Res<Mode>,
    shown: Query<&ShownIn>,
    parts: Query<(Entity, Option<&RenderLayers>), FieldParts>,
) {
    let is_replaced = shown.iter().any(|part| part.0 == *mode);
    for (part, layers) in &parts {
        let layers = layers.cloned().unwrap_or_default();
        let wanted = match is_replaced {
            true => layers.clone().without(WINDOW),
            false => layers.clone().with(WINDOW),
        };
        if layers != wanted {
            commands.entity(part).insert(wanted);
        }
    }
}

/// Whatever was using the pointer in the view, such as the section's handles, is gone.
fn let_go_of_pointer(mut taken: ResMut<ViewPointerTaken>) {
    taken.0 = false;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The view is never empty for a moment.
    #[test]
    fn the_field_stays_until_there_is_something_in_its_place() {
        let mut app = App::new();
        app.add_message::<Action>()
            .init_resource::<ViewPointerTaken>()
            .add_plugins(ModePlugin);
        let source_entity = app
            .world_mut()
            .spawn(SdfPipeline::new(Handle::default()))
            .id();
        let field = (app.world_mut())
            .spawn((
                RaymarchRenderTarget { source_entity },
                RenderLayers::layer(WINDOW),
            ))
            .id();
        let is_shown = |app: &mut App| {
            app.update();
            let layers = app.world().get::<RenderLayers>(field).unwrap();
            layers.intersects(&RenderLayers::layer(WINDOW))
        };
        app.insert_resource(Mode::Mesh);
        assert!(is_shown(&mut app));
        let mesh = app.world_mut().spawn(ShownIn(Mode::Mesh)).id();
        assert!(!is_shown(&mut app));
        app.world_mut().despawn(mesh);
        assert!(is_shown(&mut app));
    }
}
