//! The panels around the 3D view, in which the user builds a model. One lists the pipeline's steps,
//! and another edits the script of the selected step. The toolbar, the view cube and the measuring
//! tools are drawn over the view.
//!
//! Nothing here changes the object directly. Changes are sent as commands, except for text that is
//! typed into a script or a module: [`crate::object::Editing`] holds that until it settles.

use std::path::Path;

use bevy::{
    camera::{CameraOutputMode, visibility::RenderLayers},
    prelude::*,
    render::render_resource::BlendState,
};
use bevy_egui::{EguiGlobalSettings, EguiPlugin, EguiPrimaryContextPass, PrimaryEguiContext};
use distill_bevy::{PipelineStep, SCRIPT_EXTENSION};

use crate::{object::EditingPlugin, ui::theme};

mod exported;
mod frame_rate;
mod highlight;
mod layout;
mod legends;
mod library;
mod measure;
mod notes;
mod progress;
mod search;
mod section_gizmo;
mod size;
mod text_field;
mod toolbar;
mod view_cube;

use frame_rate::FrameRate;
use layout::Functions;
#[cfg(test)]
pub use library::{MODULE, SCRIPT};

/// Adds the panels around the 3D view, the toolbar and the tools in the view.
pub struct EditorPlugin;

impl Plugin for EditorPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            EguiPlugin::default(),
            EditingPlugin,
            section_gizmo::SectionGizmoPlugin,
            measure::MeasurePlugin,
            layout::ScriptWindowPlugin,
            library::LibraryPlugin,
            size::SizePlugin,
        ))
        // Input is not taken away from the rest of the app when the editor wants it. The camera
        // and the app's keys check `EguiWantsInput` themselves. If the input were taken away, a
        // camera drag would end as soon as it passed over a window.
        .insert_resource(EguiGlobalSettings {
            // The editor draws through its own camera; see `spawn_ui_camera`.
            auto_create_primary_context: false,
            ..default()
        })
        .add_systems(Startup, spawn_ui_camera)
        .insert_resource(Editor::default())
        .add_systems(Update, (theme::style_windows, frame_rate::count_frames))
        .add_systems(EguiPrimaryContextPass, layout::draw_editor);
    }
}

/// Spawns a camera that only draws the editor, over the whole window. The 3D camera cannot draw
/// the editor, because its viewport shrinks to make room for docked panels, and the editor would
/// shrink with it.
fn spawn_ui_camera(mut commands: Commands) {
    commands.spawn((
        PrimaryEguiContext,
        Camera2d,
        RenderLayers::none(),
        Camera {
            // Draw after the 3D camera, on top of what it drew.
            order: 1,
            output_mode: CameraOutputMode::Write {
                blend_state: Some(BlendState::ALPHA_BLENDING),
                clear_color: ClearColorConfig::None,
            },
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..default()
        },
    ));
}

/// What a step is called in the list if it has no name and no script file.
const UNNAMED: &str = "(unnamed)";

/// What the panels show, and how. What the user is changing is in [`crate::object::Editing`].
#[derive(Resource, Debug)]
pub struct Editor {
    /// Whether the pipeline's panel is shown.
    show_pipeline: bool,
    script: ScriptPlace,
    /// The list of the library's functions beside the script, while it is shown.
    functions: Option<Functions>,
    /// What may be wrong with the model, according to the last time it settled. This is only for
    /// the 3D view, which goes on showing it while the model settles.
    warnings: Vec<crate::warnings::Warning>,
    frame_rate: FrameRate,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            show_pipeline: true,
            script: ScriptPlace::Panel,
            functions: None,
            warnings: Vec::new(),
            frame_rate: FrameRate::default(),
        }
    }
}

/// Where the script editor is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScriptPlace {
    Hidden,
    /// Along the bottom of the app's window.
    Panel,
    /// In a separate window.
    Window,
}

/// What to call `step` in the list: its name or operation, or else the name of its script file.
fn step_name(step: &PipelineStep, asset_server: &AssetServer) -> String {
    let file = || {
        let path = asset_server.get_path(step.script()?.id())?;
        script_name(path.path()).map(str::to_string)
    };
    (step.label().map(str::to_string))
        .or_else(file)
        .unwrap_or_else(|| UNNAMED.to_string())
}

/// How the step number `index`, counted from 0, is listed: "2. ripple".
fn step_title(index: usize, step: &PipelineStep, asset_server: &AssetServer) -> String {
    format!("{}. {}", index + 1, step_name(step, asset_server))
}

/// The name of the script file at `path`, without the extension.
fn script_name(path: &Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    Some(
        name.strip_suffix(SCRIPT_EXTENSION)
            .and_then(|name| name.strip_suffix('.'))
            .unwrap_or(name),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_are_named_by_their_file() {
        fn name(path: &str) -> Option<&str> {
            script_name(Path::new(path))
        }
        assert_eq!(
            name("scripts/blend_sphere.distill.wesl"),
            Some("blend_sphere")
        );
        assert_eq!(name("scripts/plain"), Some("plain"));
    }
}
