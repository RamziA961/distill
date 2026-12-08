//! A side panel to pick the script run on the model, edit it live, set its parameters and
//! save it. Edits go into the script's asset as they settle, the same path a saved file
//! takes, so compiling, errors and keeping the last version that compiled are
//! `distill_bevy`'s; the file changes only on save.

use std::{
    io,
    path::{Path, PathBuf},
};

use bevy::{
    asset::io::file::FileAssetReader,
    camera::{CameraOutputMode, visibility::RenderLayers},
    prelude::*,
    render::render_resource::BlendState,
};
use bevy_egui::{EguiGlobalSettings, EguiPlugin, EguiPrimaryContextPass, PrimaryEguiContext};
use distill_bevy::{Pipeline, SCRIPT_EXTENSION, ScriptSource, SdfPipeline};

mod highlight;
mod panel;

/// The folder of scripts, under the asset folder.
pub(crate) const SCRIPTS_FOLDER: &str = "scripts";

/// How long the text must rest before an edit is compiled, so errors do not flash up for
/// every half-typed word.
const SETTLE_SECONDS: f64 = 0.2;

pub struct EditorPlugin;

impl Plugin for EditorPlugin {
    fn build(&self, app: &mut App) {
        let assets = FileAssetReader::get_base_path().join("assets");
        app.add_plugins(EguiPlugin::default())
            // While the editor has the keyboard, the app's keys (moving, export, snapshot,
            // cursor) see nothing.
            .insert_resource(EguiGlobalSettings {
                enable_absorb_bevy_input_system: true,
                // The editor draws through its own camera; see `spawn_ui_camera`.
                auto_create_primary_context: false,
                ..default()
            })
            .add_systems(Startup, spawn_ui_camera)
            .insert_resource(Editor::new(assets))
            .add_systems(Update, (follow_target, apply_settled_edit).chain())
            .add_systems(EguiPrimaryContextPass, panel::draw_panel);
    }
}

/// A camera that draws only the editor, over the whole window. The editor cannot draw
/// through the 3D camera: that camera's viewport shrinks to make room for a docked editor,
/// and the editor would shrink with it.
fn spawn_ui_camera(mut commands: Commands) {
    commands.spawn((
        PrimaryEguiContext,
        Camera2d,
        RenderLayers::none(),
        Camera {
            // After the 3D camera, blended over what it drew.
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

#[derive(Resource, Debug)]
pub struct Editor {
    /// The asset folder, where scripts are read from and saved to.
    assets: PathBuf,
    /// Asset paths of the scripts in [`SCRIPTS_FOLDER`], sorted.
    available: Vec<String>,
    /// Why the list of scripts could not be read, if it could not.
    list_error: Option<String>,
    open: Option<OpenScript>,
    /// The step whose script is open, counted from 0.
    selected: usize,
    placement: panel::Placement,
}

/// The script being edited: the target's script.
#[derive(Debug)]
struct OpenScript {
    handle: Handle<ScriptSource>,
    /// Its asset path, if it has one.
    path: Option<String>,
    /// What the editor shows. `None` until the asset has loaded.
    text: Option<String>,
    /// The text last put in, or taken from, the asset.
    applied: String,
    /// The text in the file, as far as the editor knows.
    saved: String,
    /// When the text last changed, if it changed after `applied`.
    edited_at: Option<f64>,
    /// Why the last save failed, if it did.
    save_error: Option<String>,
}

impl Editor {
    fn new(assets: PathBuf) -> Self {
        let mut editor = Self {
            assets,
            available: Vec::new(),
            list_error: None,
            open: None,
            selected: 0,
            placement: default(),
        };
        editor.refresh_list();
        editor
    }

    fn refresh_list(&mut self) {
        match list_scripts(&self.assets) {
            Ok(available) => {
                self.available = available;
                self.list_error = None;
            }
            Err(error) => self.list_error = Some(format!("cannot list the scripts: {error}")),
        }
    }
}

impl OpenScript {
    fn new(handle: Handle<ScriptSource>, path: Option<String>) -> Self {
        Self {
            handle,
            path,
            text: None,
            applied: String::new(),
            saved: String::new(),
            edited_at: None,
            save_error: None,
        }
    }

    fn unsaved(&self) -> bool {
        self.text.as_ref().is_some_and(|text| *text != self.saved)
    }

    /// Takes in the asset's text when it is new to the editor: on first load, or when the
    /// file changed outside the editor. Edits not yet saved win over the file.
    fn take_asset_text(&mut self, asset: &str) {
        if self.text.is_some() && asset == self.applied {
            return;
        }
        match &self.text {
            Some(text) if *text != self.saved => {
                // Put the edits back in over the file's text.
                self.edited_at.get_or_insert(f64::NEG_INFINITY);
                self.saved = asset.to_string();
            }
            _ => {
                self.text = Some(asset.to_string());
                self.saved = asset.to_string();
                self.edited_at = None;
            }
        }
        self.applied = asset.to_string();
    }

    /// The text to put in the asset at `now`, once it has rested for [`SETTLE_SECONDS`].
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

    fn save(&mut self, assets: &Path) {
        let (Some(path), Some(text)) = (&self.path, &self.text) else {
            return;
        };
        self.save_error = match std::fs::write(assets.join(path), text) {
            Ok(()) => {
                self.saved = text.clone();
                None
            }
            Err(error) => Some(format!("cannot save {path}: {error}")),
        };
    }
}

/// Asset paths of the scripts in the [`SCRIPTS_FOLDER`] of `assets`, sorted.
fn list_scripts(assets: &Path) -> io::Result<Vec<String>> {
    let suffix = format!(".{SCRIPT_EXTENSION}");
    let mut scripts: Vec<String> = std::fs::read_dir(assets.join(SCRIPTS_FOLDER))?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(&suffix))
        .map(|name| format!("{SCRIPTS_FOLDER}/{name}"))
        .collect();
    scripts.sort();
    Ok(scripts)
}

/// The name a script is listed under: its file name without the extension.
fn display_name(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(&format!(".{SCRIPT_EXTENSION}"))
        .unwrap_or(name)
}

/// Opens the selected step's script whenever it changes, and keeps the editor's text in
/// step with the asset.
fn follow_target(
    mut editor: ResMut<Editor>,
    targets: Query<&SdfPipeline>,
    pipelines: Res<Assets<Pipeline>>,
    sources: Res<Assets<ScriptSource>>,
    asset_server: Res<AssetServer>,
) {
    let steps = targets
        .iter()
        .next()
        .and_then(|target| pipelines.get(&target.pipeline))
        .map_or(&[][..], |pipeline| &pipeline.steps[..]);
    editor.selected = editor.selected.min(steps.len().saturating_sub(1));
    let Some(step) = steps.get(editor.selected) else {
        editor.open = None;
        return;
    };
    if editor
        .open
        .as_ref()
        .is_none_or(|open| open.handle.id() != step.script.id())
    {
        let path = asset_server
            .get_path(step.script.id())
            .map(|path| path.to_string());
        editor.open = Some(OpenScript::new(step.script.clone(), path));
    }
    let open = editor.open.as_mut().expect("opened above");
    if let Some(source) = sources.get(&open.handle) {
        open.take_asset_text(&source.text);
    }
}

fn apply_settled_edit(
    mut editor: ResMut<Editor>,
    mut sources: ResMut<Assets<ScriptSource>>,
    time: Res<Time<Real>>,
) {
    let Some(open) = editor.open.as_mut() else {
        return;
    };
    if let Some(text) = open.settled_edit(time.elapsed_secs_f64())
        && let Some(mut source) = sources.get_mut(&open.handle)
    {
        source.text = text;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(text: &str) -> OpenScript {
        let mut open = OpenScript::new(Handle::default(), Some("scripts/a.distill.wesl".into()));
        open.take_asset_text(text);
        open
    }

    fn edit(open: &mut OpenScript, text: &str, at: f64) {
        open.text = Some(text.to_string());
        open.edited_at = Some(at);
    }

    #[test]
    fn the_asset_text_is_shown_once_loaded() {
        let open = loaded("a");
        assert_eq!(open.text.as_deref(), Some("a"));
        assert!(!open.unsaved());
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
        assert!(open.unsaved());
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
    fn a_file_changed_elsewhere_replaces_saved_text() {
        let mut open = loaded("a");
        open.take_asset_text("from elsewhere");
        assert_eq!(open.text.as_deref(), Some("from elsewhere"));
        assert!(!open.unsaved());
    }

    #[test]
    fn a_file_changed_elsewhere_does_not_replace_unsaved_edits() {
        let mut open = loaded("a");
        edit(&mut open, "mine", 1.0);
        assert_eq!(open.settled_edit(2.0).as_deref(), Some("mine"));
        open.take_asset_text("from elsewhere");
        assert_eq!(open.text.as_deref(), Some("mine"));
        assert!(open.unsaved());
        // And the edits go back in, over the file's version.
        assert_eq!(open.settled_edit(2.1).as_deref(), Some("mine"));
    }

    #[test]
    fn saving_writes_the_file() {
        let dir = std::env::temp_dir().join(format!("distill-editor-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(SCRIPTS_FOLDER)).unwrap();
        let mut open = loaded("a");
        edit(&mut open, "saved", 1.0);
        open.save(&dir);
        let written = std::fs::read_to_string(dir.join("scripts/a.distill.wesl"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(written.unwrap(), "saved");
        assert!(!open.unsaved());
        assert_eq!(open.save_error, None);
    }

    #[test]
    fn a_failed_save_is_reported_and_stays_unsaved() {
        let mut open = loaded("a");
        edit(&mut open, "b", 1.0);
        open.save(Path::new("/nonexistent/distill"));
        assert!(open.save_error.is_some());
        assert!(open.unsaved());
    }

    #[test]
    fn the_example_scripts_are_listed() {
        let scripts =
            list_scripts(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/assets"))).unwrap();
        assert!(scripts.contains(&"scripts/offset.distill.wesl".to_string()));
        assert!(scripts.is_sorted());
        assert!(scripts.iter().all(|path| path.ends_with(".distill.wesl")));
    }

    #[test]
    fn scripts_are_listed_by_file_name() {
        assert_eq!(
            display_name("scripts/blend_sphere.distill.wesl"),
            "blend_sphere"
        );
    }
}
