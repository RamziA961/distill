//! What the user is typing or dragging, before it becomes a part of the object.
//!
//! Text that is typed into a script or a module is not used at once, because it would show an error
//! for every half-typed word. It is held in [`Editing`] until the user pauses, and then replaces the
//! text in the object, which `distill_bevy` compiles and runs. Saving must not lose what was typed
//! last, so the code that saves calls [`Editing::flush`] first, which does not wait for the pause.

use std::collections::BTreeMap;

use bevy::prelude::*;
use distill_bevy::{Pipeline, PipelineStep, ScriptModules, ScriptSource, SdfPipeline};

use super::OpenObject;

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
    /// The step that is selected, counted from 0.
    pub selected: usize,
    /// The module that is shown instead of that step. If the object has no module of this name,
    /// because it was removed, for example, the step is shown after all.
    pub module: Option<String>,
    /// The text of that module, or the script of that step. This is `None` if the step does not run
    /// one.
    pub open: Option<OpenText>,
    /// A number for each of the object's modules that was shown. One that takes the name of a removed
    /// module gets another number.
    shown_modules: BTreeMap<String, usize>,
    /// The last of those numbers.
    last_shown: usize,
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

/// What a text in the editor is the text of.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TextOf {
    /// The script of a step.
    Script(Handle<ScriptSource>),
    /// The module of this name, which is one of these.
    Module(Handle<ScriptModules>, String),
}

impl TextOf {
    /// The text that is in the object now. This is `None` until it has loaded, and once it is gone.
    fn get<'a>(
        &self,
        sources: &'a Assets<ScriptSource>,
        modules: &'a Assets<ScriptModules>,
    ) -> Option<&'a str> {
        match self {
            Self::Script(script) => Some(&sources.get(script)?.text),
            Self::Module(all, name) => modules.get(all)?.0.get(name).map(String::as_str),
        }
    }

    /// Replaces the text in the object, unless it is gone.
    fn set(
        &self,
        text: String,
        sources: &mut Assets<ScriptSource>,
        modules: &mut Assets<ScriptModules>,
    ) {
        match self {
            Self::Script(script) => {
                if let Some(mut source) = sources.get_mut(script) {
                    source.text = text;
                }
            }
            Self::Module(all, name) => {
                if let Some(mut all) = modules.get_mut(all)
                    && all.0.contains_key(name)
                {
                    all.0.insert(name.clone(), text);
                }
            }
        }
    }
}

/// The text that is being edited: that of the selected module, or the script of the selected step.
#[derive(Debug)]
pub struct OpenText {
    pub of: TextOf,
    /// Tells modules apart that had the same name one after the other. The text field keeps what was
    /// typed in it, to undo that, and this must not end up in another module.
    pub number: usize,
    /// The text that the editor shows. This is `None` until it has loaded.
    pub text: Option<String>,
    /// The text that was last put into the object or taken from it.
    applied: String,
    /// When the text last changed, if that was after `applied`.
    pub edited_at: Option<f64>,
}

impl Editing {
    /// Puts in edits that are still settling, so that they are saved with the object.
    pub fn flush(
        &mut self,
        sources: &mut Assets<ScriptSource>,
        modules: &mut Assets<ScriptModules>,
    ) {
        self.put_settled_edit(f64::INFINITY, sources, modules);
    }

    /// Puts the edit of the open text into the object, if it has settled by the time `now`. The
    /// object's texts are only marked as changed in that case, because this compiles the scripts and
    /// runs the pipeline again.
    fn put_settled_edit(
        &mut self,
        now: f64,
        sources: &mut Assets<ScriptSource>,
        modules: &mut Assets<ScriptModules>,
    ) {
        if let Some(open) = &mut self.open
            && let Some(text) = open.settled_edit(now)
        {
            open.of.set(text, sources, modules);
        }
    }

    /// The name and the text of the one of `modules` that is shown instead of the selected step, if
    /// one is.
    pub fn shown_module<'a>(
        &self,
        modules: &'a BTreeMap<String, String>,
    ) -> Option<(&'a String, &'a String)> {
        modules.get_key_value(self.module.as_ref()?)
    }

    /// What is being typed in and its text, if any of it is still settling.
    pub fn typing(&self) -> Option<(&TextOf, &str)> {
        let open = self.open.as_ref()?;
        open.edited_at?;
        Some((&open.of, open.text.as_deref()?))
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

    /// Shows the module `name`, instead of the selected step.
    pub fn select_module(&mut self, name: String) {
        self.module = Some(name);
    }

    /// Keeps showing the module `from` if it is the one that is shown, now that it is called `to`.
    pub fn module_renamed(&mut self, from: &str, to: &str) {
        if self.module.as_deref() == Some(from) {
            self.select_module(to.to_string());
        }
    }

    /// The number of the module `name`, which is being shown.
    fn number_of(&mut self, name: &str) -> usize {
        if !self.shown_modules.contains_key(name) {
            self.last_shown += 1;
            self.shown_modules.insert(name.to_string(), self.last_shown);
        }
        self.shown_modules[name]
    }

    /// Goes back to the first step, for an object that has just been opened.
    pub fn object_replaced(&mut self) {
        self.shown_modules.clear();
        self.select_step(0);
    }
}

impl OpenText {
    pub fn new(of: TextOf) -> Self {
        Self {
            of,
            number: 0,
            text: None,
            applied: String::new(),
            edited_at: None,
        }
    }

    /// Takes in the object's `text` once it loads, and whenever something other than the editor
    /// changes it. This does not happen while edits are waiting to go in.
    pub fn take_in(&mut self, text: &str) {
        if self.text.is_none() || (text != self.applied && self.edited_at.is_none()) {
            self.text = Some(text.to_string());
            self.applied = text.to_string();
        }
    }

    /// The text to put into the object at the time `now`, once it has been unchanged for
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

/// Opens the text of the selected module or step whenever another one is selected, and keeps the
/// text in the editor the same as the object's.
fn follow_target(
    mut editing: ResMut<Editing>,
    object: Option<Res<OpenObject>>,
    targets: Query<&SdfPipeline>,
    pipelines: Res<Assets<Pipeline>>,
    mut sources: ResMut<Assets<ScriptSource>>,
    mut modules: ResMut<Assets<ScriptModules>>,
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
    let all = (object.as_deref()).and_then(|object| modules.get(object.modules()));
    (editing.shown_modules).retain(|name, _| all.is_some_and(|all| all.0.contains_key(name)));
    let module = object.and_then(|object| {
        let all = object.modules();
        let (name, _) = editing.shown_module(&modules.get(all)?.0)?;
        Some(TextOf::Module(all.clone(), name.clone()))
    });
    let script = || steps.get(selected).and_then(PipelineStep::script);
    let shown = module.or_else(|| script().cloned().map(TextOf::Script));
    if editing.open.as_ref().map(|open| &open.of) != shown.as_ref() {
        // Put in edits that have not settled yet, so that nothing is lost when something else is
        // selected.
        editing.flush(&mut sources, &mut modules);
        editing.open = shown.map(|of| {
            let number = match &of {
                TextOf::Script(_) => 0,
                TextOf::Module(_, name) => editing.number_of(name),
            };
            OpenText {
                number,
                ..OpenText::new(of)
            }
        });
    }
    if let Some(open) = editing.open.as_mut()
        && let Some(text) = open.of.get(&sources, &modules)
    {
        open.take_in(text);
    }
}

fn apply_settled_edit(
    mut editing: ResMut<Editing>,
    mut sources: ResMut<Assets<ScriptSource>>,
    mut modules: ResMut<Assets<ScriptModules>>,
    time: Res<Time<Real>>,
) {
    editing.put_settled_edit(time.elapsed_secs_f64(), &mut sources, &mut modules);
}

/// Puts in edits that are still settling, before something else changes the same text. Without a
/// window there are none.
pub fn settle_typing(
    editing: Option<ResMut<Editing>>,
    sources: Option<ResMut<Assets<ScriptSource>>>,
    modules: Option<ResMut<Assets<ScriptModules>>>,
) {
    if let (Some(mut editing), Some(mut sources), Some(mut modules)) = (editing, sources, modules) {
        editing.flush(&mut sources, &mut modules);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(text: &str) -> OpenText {
        let mut open = OpenText::new(TextOf::Script(Handle::default()));
        open.take_in(text);
        open
    }

    fn edit(open: &mut OpenText, text: &str, at: f64) {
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
    fn the_objects_text_is_shown_once_loaded() {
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
        open.take_in("ab");
        assert_eq!(open.text.as_deref(), Some("abc"));
    }

    #[test]
    fn a_change_from_elsewhere_is_taken_in() {
        let mut open = loaded("a");
        open.take_in("from elsewhere");
        assert_eq!(open.text.as_deref(), Some("from elsewhere"));
    }

    #[test]
    fn a_change_from_elsewhere_does_not_replace_waiting_edits() {
        let mut open = loaded("a");
        edit(&mut open, "mine", 1.0);
        open.take_in("from elsewhere");
        assert_eq!(open.text.as_deref(), Some("mine"));
        assert_eq!(open.settled_edit(2.0).as_deref(), Some("mine"));
    }
}
