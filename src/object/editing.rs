//! What the user is typing or dragging, before it becomes a part of the object.
//!
//! Text that is typed into a script is not used at once, because it would show an error for every
//! half-typed word. It is held in [`Editing`] until the user pauses, and then replaces the script,
//! which `distill_bevy` compiles and runs. Saving must not lose what was typed last, so the code
//! that saves calls [`Editing::flush`] first, which does not wait for the pause.

use bevy::prelude::*;
use distill_bevy::{Pipeline, PipelineStep, ScriptSource, SdfPipeline};

/// How long the text must stay unchanged before an edit is compiled, so that errors do not
/// appear for every half-typed word.
const SETTLE_SECONDS: f64 = 0.2;

/// Adds [`Editing`], and keeps it up to date with the open object. This is only added with a
/// window, because nothing is typed without one.
pub struct EditingPlugin;

impl Plugin for EditingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Editing>()
            .add_systems(Update, (follow_target, apply_settled_edit).chain());
    }
}

/// The step or module that the user has selected, and what they are typing or dragging.
#[derive(Resource, Debug, Default)]
pub struct Editing {
    /// The step whose script is open, counted from 0.
    pub selected: usize,
    /// The module that is shown instead of that step. If the object has no module of this name,
    /// because it was removed, for example, the step is shown after all.
    pub module: Option<String>,
    /// The script of that step, or `None` if it does not run one.
    pub open: Option<OpenScript>,
    box_edit: Option<BoxEdit>,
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
pub struct OpenScript {
    pub handle: Handle<ScriptSource>,
    /// The text that the editor shows. This is `None` until the asset has loaded.
    pub text: Option<String>,
    /// The text that was last put into the asset or taken from it.
    applied: String,
    /// When the text last changed, if that was after `applied`.
    pub edited_at: Option<f64>,
}

impl Editing {
    /// Puts in edits that are still settling, so that they are saved with the object.
    pub fn flush(&mut self, sources: &mut Assets<ScriptSource>) {
        if let Some(open) = self.open.as_mut() {
            put_settled_edit(open, f64::INFINITY, sources);
        }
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

    /// Shows the step number `step`, instead of any module.
    pub fn select_step(&mut self, step: usize) {
        self.selected = step;
        self.module = None;
    }

    /// Goes back to the first step, for an object that has just been opened.
    pub fn object_replaced(&mut self) {
        self.select_step(0);
    }
}

impl OpenScript {
    pub fn new(handle: Handle<ScriptSource>) -> Self {
        Self {
            handle,
            text: None,
            applied: String::new(),
            edited_at: None,
        }
    }

    /// Takes in the asset's text once it loads, and whenever something other than the editor
    /// changes it. This does not happen while edits are waiting to go in.
    pub fn take_asset_text(&mut self, asset: &str) {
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
    mut editing: ResMut<Editing>,
    targets: Query<&SdfPipeline>,
    pipelines: Res<Assets<Pipeline>>,
    mut sources: ResMut<Assets<ScriptSource>>,
) {
    let steps = targets
        .iter()
        .next()
        .and_then(|target| pipelines.get(&target.pipeline))
        .map_or(&[][..], |pipeline| &pipeline.steps[..]);
    let selected = editing.selected.min(steps.len().saturating_sub(1));
    if editing.selected != selected {
        editing.selected = selected;
    }
    let script = steps.get(selected).and_then(PipelineStep::script);
    if editing.open.as_ref().map(|open| open.handle.id()) != script.map(Handle::id) {
        // Put in edits that have not settled yet, so that nothing is lost when switching steps.
        editing.flush(&mut sources);
        editing.open = script.cloned().map(OpenScript::new);
    }
    if let Some(open) = editing.open.as_mut()
        && let Some(source) = sources.get(&open.handle)
    {
        open.take_asset_text(&source.text);
    }
}

fn apply_settled_edit(
    mut editing: ResMut<Editing>,
    mut sources: ResMut<Assets<ScriptSource>>,
    time: Res<Time<Real>>,
) {
    if let Some(open) = editing.open.as_mut() {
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
        let mut editing = Editing::default();
        editing.hold_box_size(model, 5.0);
        assert_eq!(editing.take_box_size(model), Some(5.0));
        assert_eq!(editing.take_box_size(model), None, "taken once");
        editing.hold_box_size(model, 5.0);
        assert_eq!(editing.take_box_size(other), None);
        assert_eq!(editing.take_box_size(model), None, "dropped");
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
}
