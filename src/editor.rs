//! The editor. One panel shows the model's pipeline, which is built step by step, and another
//! edits the script of the selected step live. Once an edit settles, it goes into the script's
//! asset, in the same way as when a file changes. Compiling, showing errors and keeping the last
//! version that compiled are therefore up to `distill_bevy`.
//!
//! Changes to the pipeline are sent as commands. A step that is added gets a new script that
//! only exists in memory. When the object is saved, the script is stored in the object file with
//! the pipeline.

use std::path::Path;

use bevy::{
    camera::{CameraOutputMode, visibility::RenderLayers},
    prelude::*,
    render::render_resource::BlendState,
};
use bevy_egui::{EguiGlobalSettings, EguiPlugin, EguiPrimaryContextPass, PrimaryEguiContext};
use distill_bevy::{Pipeline, PipelineStep, SCRIPT_EXTENSION, ScriptSource, SdfPipeline};

mod frame_rate;
mod highlight;
mod icon;
mod layout;
mod legends;
mod library;
mod measure;
mod notes;
mod search;
mod section_gizmo;
mod text_field;
mod toolbar;
mod view_cube;
mod warnings;

use frame_rate::FrameRate;
pub use icon::Icon;
use layout::Functions;
#[cfg(test)]
pub use library::BLANK;
pub use measure::ModelTotals;
use warnings::Warning;

/// How long the text must stay unchanged before an edit is compiled, so that errors do not
/// appear for every half-typed word.
const SETTLE_SECONDS: f64 = 0.2;

pub struct EditorPlugin;

impl Plugin for EditorPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            EguiPlugin::default(),
            section_gizmo::SectionGizmoPlugin,
            measure::MeasurePlugin,
            layout::ScriptWindowPlugin,
            library::LibraryPlugin,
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
        .add_systems(Update, (follow_target, apply_settled_edit).chain())
        .add_systems(Update, (icon::add_icon_font, frame_rate::count_frames))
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

#[derive(Resource, Debug)]
pub struct Editor {
    open: Option<OpenScript>,
    /// The step whose script is open, counted from 0.
    selected: usize,
    /// Whether the pipeline's panel is shown.
    show_pipeline: bool,
    script: ScriptPlace,
    /// The list of the library's functions beside the script, while it is shown.
    functions: Option<Functions>,
    box_edit: Option<BoxEdit>,
    /// What may be wrong with the model, according to the last time it settled.
    warnings: Vec<Warning>,
    frame_rate: FrameRate,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            open: None,
            selected: 0,
            show_pipeline: true,
            script: ScriptPlace::Panel,
            functions: None,
            box_edit: None,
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

/// A size that is being typed or dragged in the field for the work box, and has not been set
/// yet.
#[derive(Clone, Copy, Debug)]
struct BoxEdit {
    /// The model that the size is for, so that no other model gets it.
    model: Entity,
    size: f32,
}

/// The script that is being edited, which is that of the selected step.
#[derive(Debug)]
struct OpenScript {
    handle: Handle<ScriptSource>,
    /// The text that the editor shows. This is `None` until the asset has loaded.
    text: Option<String>,
    /// The text that was last put into the asset or taken from it.
    applied: String,
    /// When the text last changed, if that was after `applied`.
    edited_at: Option<f64>,
}

impl Editor {
    /// Puts in edits that are still settling, so that they are saved with the object.
    pub fn flush(&mut self, sources: &mut Assets<ScriptSource>) {
        if let Some(open) = self.open.as_mut() {
            put_settled_edit(open, f64::INFINITY, sources);
        }
    }

    /// Lists what may be wrong with the model, as in the corner of the 3D view.
    pub fn list_warnings(&self, ui: &mut bevy_egui::egui::Ui) {
        warnings::list(ui, &self.warnings);
    }

    /// The script that is being typed in and its text, if any of it is still settling.
    pub fn typing(&self) -> Option<(AssetId<ScriptSource>, &str)> {
        let open = self.open.as_ref()?;
        open.edited_at?;
        Some((open.handle.id(), open.text.as_deref()?))
    }

    /// Keeps the size that is being typed or dragged for the work box of `model`, until it is
    /// set.
    pub fn hold_box_size(&mut self, model: Entity, size: f32) {
        self.box_edit = Some(BoxEdit { model, size });
    }

    /// Takes the size that is still being typed or dragged for the work box of `model`. If the
    /// size is left over from another model, it is dropped.
    pub fn take_box_size(&mut self, model: Entity) -> Option<f32> {
        let edit = self.box_edit.take()?;
        (edit.model == model).then_some(edit.size)
    }

    /// Goes back to the first step, for an object that has just been opened.
    pub fn object_replaced(&mut self) {
        self.selected = 0;
    }

    /// The step whose script is open, counted from 0. Changes to the list of steps update this,
    /// so that the same step stays open.
    pub fn selected_mut(&mut self) -> &mut usize {
        &mut self.selected
    }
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

impl OpenScript {
    fn new(handle: Handle<ScriptSource>) -> Self {
        Self {
            handle,
            text: None,
            applied: String::new(),
            edited_at: None,
        }
    }

    /// Takes in the asset's text once it loads, and whenever something other than the editor
    /// changes it. This does not happen while edits are waiting to go in.
    fn take_asset_text(&mut self, asset: &str) {
        if self.text.is_none() || (asset != self.applied && self.edited_at.is_none()) {
            self.text = Some(asset.to_string());
            self.applied = asset.to_string();
        }
    }

    /// The text to put into the asset at the time `now`, once it has been unchanged for
    /// [`SETTLE_SECONDS`].
    fn settled_edit(&mut self, now: f64) -> Option<String> {
        let edited_at = self.edited_at?;
        let text = self.text.as_ref()?;
        if now - edited_at < SETTLE_SECONDS {
            return None;
        }
        self.edited_at = None;
        if *text == self.applied {
            return None;
        }
        self.applied = text.clone();
        Some(text.clone())
    }
}

/// Opens the script of the selected step whenever another step is selected, and keeps the
/// editor's text and the asset the same.
fn follow_target(
    mut editor: ResMut<Editor>,
    targets: Query<&SdfPipeline>,
    pipelines: Res<Assets<Pipeline>>,
    mut sources: ResMut<Assets<ScriptSource>>,
) {
    let steps = targets
        .iter()
        .next()
        .and_then(|target| pipelines.get(&target.pipeline))
        .map_or(&[][..], |pipeline| &pipeline.steps[..]);
    let selected = editor.selected.min(steps.len().saturating_sub(1));
    if editor.selected != selected {
        editor.selected = selected;
    }
    let script = steps.get(selected).and_then(PipelineStep::script);
    if editor.open.as_ref().map(|open| open.handle.id()) != script.map(Handle::id) {
        // Put in edits that have not settled yet, so that nothing is lost when switching steps.
        editor.flush(&mut sources);
        editor.open = script.cloned().map(OpenScript::new);
    }
    if let Some(open) = editor.open.as_mut()
        && let Some(source) = sources.get(&open.handle)
    {
        open.take_asset_text(&source.text);
    }
}

fn apply_settled_edit(
    mut editor: ResMut<Editor>,
    mut sources: ResMut<Assets<ScriptSource>>,
    time: Res<Time<Real>>,
) {
    if let Some(open) = editor.open.as_mut() {
        put_settled_edit(open, time.elapsed_secs_f64(), &mut sources);
    }
}

/// Puts the edit in `open` into its asset, if it has settled by the time `now`. The asset is
/// only marked as changed in that case, because this recompiles the script and runs the pipeline
/// again.
fn put_settled_edit(open: &mut OpenScript, now: f64, sources: &mut Assets<ScriptSource>) {
    if let Some(text) = open.settled_edit(now)
        && let Some(mut source) = sources.get_mut(&open.handle)
    {
        source.text = text;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(text: &str) -> OpenScript {
        let mut open = OpenScript::new(Handle::default());
        open.take_asset_text(text);
        open
    }

    fn edit(open: &mut OpenScript, text: &str, at: f64) {
        open.text = Some(text.to_string());
        open.edited_at = Some(at);
    }

    #[test]
    fn a_work_box_edit_is_only_for_the_model_it_was_made_on() {
        let (model, other) = (Entity::from_bits(1), Entity::from_bits(2));
        let mut editor = Editor::default();
        editor.hold_box_size(model, 5.0);
        assert_eq!(editor.take_box_size(model), Some(5.0));
        assert_eq!(editor.take_box_size(model), None, "taken once");
        editor.hold_box_size(model, 5.0);
        assert_eq!(editor.take_box_size(other), None);
        assert_eq!(editor.take_box_size(model), None, "dropped");
    }

    #[test]
    fn the_asset_text_is_shown_once_loaded() {
        assert_eq!(loaded("a").text.as_deref(), Some("a"));
    }

    #[test]
    fn an_empty_script_is_shown_once_loaded() {
        assert_eq!(loaded("").text.as_deref(), Some(""));
    }

    #[test]
    fn an_edit_is_applied_once_it_settles() {
        let mut open = loaded("a");
        edit(&mut open, "ab", 1.0);
        assert_eq!(open.settled_edit(1.1), None);
        assert_eq!(open.settled_edit(1.25).as_deref(), Some("ab"));
        assert_eq!(open.settled_edit(2.0), None, "applied once");
    }

    #[test]
    fn an_edit_not_yet_settled_can_be_forced_in() {
        let mut open = loaded("a");
        edit(&mut open, "ab", 1.0);
        assert_eq!(open.settled_edit(f64::INFINITY).as_deref(), Some("ab"));
    }

    #[test]
    fn typing_back_to_the_applied_text_applies_nothing() {
        let mut open = loaded("a");
        edit(&mut open, "a", 1.0);
        assert_eq!(open.settled_edit(2.0), None);
    }

    #[test]
    fn the_editors_own_edit_coming_back_changes_nothing() {
        let mut open = loaded("a");
        edit(&mut open, "ab", 1.0);
        open.settled_edit(2.0);
        edit(&mut open, "abc", 2.1);
        open.take_asset_text("ab");
        assert_eq!(open.text.as_deref(), Some("abc"));
    }

    #[test]
    fn a_change_from_elsewhere_is_taken_in() {
        let mut open = loaded("a");
        open.take_asset_text("from elsewhere");
        assert_eq!(open.text.as_deref(), Some("from elsewhere"));
    }

    #[test]
    fn a_change_from_elsewhere_does_not_replace_waiting_edits() {
        let mut open = loaded("a");
        edit(&mut open, "mine", 1.0);
        open.take_asset_text("from elsewhere");
        assert_eq!(open.text.as_deref(), Some("mine"));
        assert_eq!(open.settled_edit(2.0).as_deref(), Some("mine"));
    }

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
