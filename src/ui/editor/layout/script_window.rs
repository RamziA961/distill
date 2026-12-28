//! The script editor in a separate window, for example on another screen. While it is there, it
//! is not in the panel along the bottom of the app's window. Closing the window puts it back.

use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    ecs::schedule::ScheduleLabel,
    prelude::*,
    window::{PresentMode, WindowCloseRequested, WindowRef, WindowResolution},
};
use bevy_egui::{EguiContext, EguiSchedule, PrimaryEguiContext, egui};

use super::{Model, root_ui, script};
use crate::{
    action::Action,
    object::Editing,
    ui::{
        dialog,
        editor::{Editor, ScriptPlace},
        keymap::send_shortcuts,
    },
};

/// The window's initial size, in logical pixels.
const SIZE: UVec2 = UVec2::new(800, 640);

/// Draws the script's window, as `EguiPrimaryContextPass` draws the app's.
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct ScriptWindowPass;

/// The script's window, and the camera that draws in it.
#[derive(Component)]
struct ScriptWindow;

pub(in crate::ui::editor) struct ScriptWindowPlugin;

impl Plugin for ScriptWindowPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (dock_when_closed, open_or_close).chain())
            .add_systems(ScriptWindowPass, draw);
    }
}

/// Puts the editor back in its panel when its window is closed.
fn dock_when_closed(
    mut closing: MessageReader<WindowCloseRequested>,
    windows: Query<(), With<ScriptWindow>>,
    mut editor: ResMut<Editor>,
) {
    if closing.read().any(|close| windows.contains(close.window)) {
        editor.script = ScriptPlace::Panel;
    }
}

/// Opens the window when the editor moves there, and closes it when the editor leaves.
fn open_or_close(
    mut commands: Commands,
    editor: Res<Editor>,
    open: Query<Entity, With<ScriptWindow>>,
) {
    let wanted = editor.script == ScriptPlace::Window;
    if wanted == !open.is_empty() {
        return;
    }
    if !wanted {
        for entity in &open {
            commands.entity(entity).despawn();
        }
        return;
    }
    let window = commands
        .spawn((
            ScriptWindow,
            Window {
                title: "Script — distill".to_string(),
                resolution: WindowResolution::new(SIZE.x, SIZE.y),
                // The app's window already waits for the display. If this one did too, the app
                // would stop whenever this window is not visible.
                present_mode: PresentMode::AutoNoVsync,
                ..default()
            },
        ))
        .id();
    commands.spawn((
        ScriptWindow,
        Camera2d,
        RenderTarget::Window(WindowRef::Entity(window)),
        // Only draw the editor in this window, and nothing of the scene.
        RenderLayers::none(),
        EguiSchedule::new(ScriptWindowPass),
    ));
}

fn draw(
    mut context: Single<&mut EguiContext, With<ScriptWindow>>,
    // Dialogs always open in the main window, for either of the two.
    mut main: Single<&mut EguiContext, (With<PrimaryEguiContext>, Without<ScriptWindow>)>,
    mut editor: ResMut<Editor>,
    mut editing: ResMut<Editing>,
    model: Model,
    time: Res<Time<Real>>,
    mut requests: MessageWriter<Action>,
) {
    let ctx = context.get_mut();
    if !dialog::is_open(main.get_mut()) {
        send_shortcuts(ctx, &mut requests);
    }
    egui::CentralPanel::default().show(&mut root_ui(ctx), |ui| {
        script::contents(
            ui,
            &mut editor,
            &mut editing,
            &model,
            time.elapsed_secs_f64(),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An app that only opens and closes the window, with its editor in `place`.
    fn app(place: ScriptPlace) -> App {
        let mut app = App::new();
        app.add_message::<WindowCloseRequested>()
            .add_plugins(ScriptWindowPlugin)
            .insert_resource(Editor {
                script: place,
                ..default()
            });
        app.update();
        app
    }

    fn window(app: &mut App) -> Option<Entity> {
        let mut windows = (app.world_mut()).query_filtered::<Entity, With<Window>>();
        windows.iter(app.world()).next()
    }

    #[test]
    fn closing_its_window_puts_the_script_back_in_the_panel() {
        let mut app = app(ScriptPlace::Window);
        let window = window(&mut app).expect("opened");
        app.world_mut()
            .write_message(WindowCloseRequested { window });
        app.update();
        let editor = app.world().resource::<Editor>();
        assert_eq!(editor.script, ScriptPlace::Panel);
        assert_eq!(self::window(&mut app), None, "closed");
    }

    #[test]
    fn closing_another_window_leaves_the_script_where_it_is() {
        let mut app = app(ScriptPlace::Window);
        app.world_mut().write_message(WindowCloseRequested {
            window: Entity::PLACEHOLDER,
        });
        app.update();
        assert!(window(&mut app).is_some());
    }

    #[test]
    fn hiding_the_script_closes_its_window() {
        let mut app = app(ScriptPlace::Window);
        app.world_mut().resource_mut::<Editor>().script = ScriptPlace::Hidden;
        app.update();
        assert_eq!(window(&mut app), None);
    }
}
