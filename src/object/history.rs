//! Undo, redo and the history of changes to the steps of the open object. The history has what
//! each change was, who made it, and the steps before and after it.
//!
//! Changes are found by comparing the steps with those that were last recorded. This records
//! every kind of change in the same way. A command from the pipeline window, the keys or the
//! control server is recorded as soon as it has run, together with who sent it. Anything else,
//! such as an edit in the script editor once it has settled, is recorded at the end of the frame
//! as the user's.
//!
//! If the same person or agent changes the same name, value or script several times in quick
//! succession, this counts as one change. Undoing puts the steps back as they were. It reuses
//! the scripts that are already there, so that only those that differ are compiled again.
//! Opening or importing an object starts a new history.

use bevy::{ecs::system::SystemParam, prelude::*};
use distill_bevy::{Pipeline, PipelineStep, ScriptSource, SdfPipeline};
use distill_core::object::{ScriptFile, StepFile};

use super::{OpenObject, file::step_of};
use crate::{
    command::{CommandError, Outcome},
    ui::editor::Editor,
};

use describe::{Merge, describe};

mod describe;

/// How many changes can be undone. Older ones are forgotten.
const KEPT: usize = 200;

/// Changes to the same name, value or script count as one if they are at most this many seconds
/// apart.
const MERGE_SECONDS: f64 = 2.0;

/// Who made a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Actor {
    /// The user, in the app.
    You,
    /// A client of the control server, such as an agent.
    Agent,
}

/// A change to the steps.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    before: Vec<StepFile>,
    after: Vec<StepFile>,
    /// What the change was, in a few words: "Added hollow".
    pub change: String,
    pub by: Actor,
    /// Which later changes are merged into this one, if any.
    merges: Option<Merge>,
    /// When the change was last updated, in seconds.
    at: f64,
}

/// The changes to the steps of the open object, oldest first. The last ones may have been
/// undone.
#[derive(Resource, Debug, Default)]
pub struct History {
    entries: Vec<Entry>,
    /// How many of the entries are in effect. Those after them have been undone and can be
    /// redone.
    done: usize,
    /// The steps as they were last recorded, and the pipeline that they belong to.
    current: Option<(AssetId<Pipeline>, Vec<StepFile>)>,
    /// How many changes have been recorded. This includes undoing, redoing and opening an
    /// object.
    version: u64,
}

/// The direction in which to move through the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Undo,
    Redo,
}

impl History {
    /// The changes, oldest first. Each comes with whether it is in effect, as opposed to undone.
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = (&Entry, bool)> + ExactSizeIterator {
        self.entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry, index < self.done))
    }

    /// A number that is different for every state of the steps, for checking whether they have
    /// changed.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The change that undo would take back.
    pub fn to_undo(&self) -> Option<&Entry> {
        self.done.checked_sub(1).map(|index| &self.entries[index])
    }

    /// The change that redo would bring back.
    pub fn to_redo(&self) -> Option<&Entry> {
        self.entries.get(self.done)
    }

    /// Records `steps`, the current steps of `pipeline`. If they differ from those last
    /// recorded, the change is recorded as made by `by` at the time `now`. If the last recorded
    /// steps belong to another pipeline, a new history starts.
    fn note(&mut self, pipeline: AssetId<Pipeline>, steps: Vec<StepFile>, by: Actor, now: f64) {
        let before = match self.current.take() {
            Some((noted, before)) if noted == pipeline => before,
            _ => {
                self.entries.clear();
                self.done = 0;
                self.version += 1;
                self.current = Some((pipeline, steps));
                return;
            }
        };
        if before == steps {
            self.current = Some((pipeline, steps));
            return;
        }
        self.version += 1;
        let (change, merges) = describe(&before, &steps);
        self.entries.truncate(self.done);
        match self.entries.last_mut() {
            Some(last)
                if merges.is_some()
                    && last.merges == merges
                    && last.by == by
                    && now - last.at < MERGE_SECONDS =>
            {
                // Describe the change from the state at the start of the run: "Renamed grow to
                // swell".
                last.change = describe(&last.before, &steps).0;
                last.after = steps.clone();
                last.at = now;
                if last.before == last.after {
                    // The change was reversed, so there is nothing to undo.
                    self.entries.pop();
                }
            }
            _ => {
                self.entries.push(Entry {
                    before,
                    after: steps.clone(),
                    change,
                    by,
                    merges,
                    at: now,
                });
                if self.entries.len() > KEPT {
                    self.entries.remove(0);
                }
            }
        }
        self.done = self.entries.len();
        self.current = Some((pipeline, steps));
    }

    /// Keeps the last change open at the time `now`, so that more of the same can be merged into
    /// it. This is for when the user is still holding something, such as a value that is being
    /// dragged. However long it is held, it is one change.
    pub fn hold(&mut self, now: f64) {
        if let Some(last) = self.entries.last_mut()
            && now - last.at < MERGE_SECONDS
        {
            last.at = now;
        }
    }

    /// Moves back or forward by one change. Returns the change and the steps to put in place, or
    /// `None` if there is nothing in that direction. The next change that is recorded is not
    /// merged into the one that this moved past.
    fn step(&mut self, to: Move) -> Option<(String, Vec<StepFile>)> {
        let (index, steps) = match to {
            Move::Undo => {
                let index = self.done.checked_sub(1)?;
                self.done = index;
                (index, self.entries[index].before.clone())
            }
            Move::Redo => {
                let index = self.done;
                let entry = self.entries.get(index)?;
                self.done = index + 1;
                (index, entry.after.clone())
            }
        };
        self.version += 1;
        self.entries[index].merges = None;
        if let Some((_, current)) = self.current.as_mut() {
            *current = steps.clone();
        }
        Some((self.entries[index].change.clone(), steps))
    }
}

/// Puts `steps` into `pipeline` and reuses its scripts, so that only those that differ are
/// compiled again. Scripts that already have the text of a step are used first, and then any
/// others.
fn restore(steps: &[StepFile], pipeline: &mut Pipeline, sources: &mut Assets<ScriptSource>) {
    let mut unused: Vec<Option<Handle<ScriptSource>>> = pipeline
        .steps
        .iter()
        .filter_map(PipelineStep::script)
        .map(|script| Some(script.clone()))
        .collect();
    let text_of = |handle: &Handle<ScriptSource>, sources: &Assets<ScriptSource>| {
        sources.get(handle).map(|source| source.text.clone())
    };
    // The scripts that already have the text of a step. A built-in step does not need one.
    let mut scripts: Vec<Option<Handle<ScriptSource>>> = steps
        .iter()
        .map(|step| {
            let text = &step.script()?.text;
            let found = unused.iter().position(|handle| {
                handle
                    .as_ref()
                    .is_some_and(|handle| text_of(handle, sources).as_ref() == Some(text))
            })?;
            unused[found].take()
        })
        .collect();
    // The other steps get the scripts that are left, with the text of the step put in, or new
    // scripts.
    let mut left = unused.into_iter().flatten();
    for (script, step) in scripts.iter_mut().zip(steps) {
        let (None, Some(ScriptFile { text, .. })) = (&script, step.script()) else {
            continue;
        };
        *script = Some(match left.next() {
            Some(handle) => {
                if let Some(mut source) = sources.get_mut(&handle) {
                    source.text = text.clone();
                }
                handle
            }
            None => sources.add(ScriptSource::new(text.clone())),
        });
    }
    pipeline.steps = steps
        .iter()
        .zip(scripts)
        .map(|(step, script)| {
            step_of(step, |_| {
                script.expect("every step with a script was given one")
            })
        })
        .collect();
}

/// What is needed to record changes and to move through the history.
#[derive(SystemParam)]
pub struct Steps<'w> {
    object: Option<Res<'w, OpenObject>>,
    pipelines: ResMut<'w, Assets<Pipeline>>,
    sources: ResMut<'w, Assets<ScriptSource>>,
    history: ResMut<'w, History>,
    time: Res<'w, Time<Real>>,
}

impl Steps<'_> {
    /// Records the current steps of the open object as made by `by`, if the pipeline and every
    /// script have loaded. A pipeline that has not loaded is not the same as one without steps.
    fn note(&mut self, by: Actor) {
        let Some(object) = self
            .object
            .as_deref()
            .filter(|object| self.pipelines.contains(&object.pipeline))
        else {
            return;
        };
        let Ok(steps) = object.steps(&self.pipelines, &self.sources) else {
            return;
        };
        let now = self.time.elapsed_secs_f64();
        self.history.note(object.pipeline.id(), steps, by, now);
    }
}

/// Records any change to the steps since the last time as made by `by`. This runs before and
/// after each command.
pub fn note_changes(In(by): In<Actor>, mut steps: Steps) {
    steps.note(by);
}

/// Records a change that was not made by a command, as the user's. This runs at the end of a
/// frame in which the pipeline or a script changed, or in which another object was opened.
pub fn note_other_changes(
    mut steps: Steps,
    mut pipeline_events: MessageReader<AssetEvent<Pipeline>>,
    mut script_events: MessageReader<AssetEvent<ScriptSource>>,
) {
    // Read all of both, so that nothing is left for the next frame.
    let pipelines = pipeline_events.read().count();
    let scripts = script_events.read().count();
    let opened = steps
        .object
        .as_ref()
        .is_some_and(|object| object.is_changed());
    if pipelines + scripts > 0 || opened {
        steps.note(Actor::You);
    }
}

/// Undoes or redoes a change, for the undo and redo commands. Edits that are still settling in
/// the editor are put in first, as a change by the user, so they are the first to be undone.
pub fn move_history(
    In(to): In<Move>,
    mut steps: Steps,
    editor: Option<ResMut<Editor>>,
    mut targets: Query<&mut SdfPipeline>,
) -> Result<Outcome, CommandError> {
    if let Some(mut editor) = editor {
        editor.flush(&mut steps.sources);
    }
    steps.note(Actor::You);
    let (pipeline, model) = steps
        .object
        .as_deref()
        .map(|object| (object.pipeline.clone(), object.model))
        .ok_or_else(|| CommandError::new("No object is open."))?;
    // Check this before moving through the history, because the history must not move if the
    // steps cannot.
    if steps.pipelines.get(&pipeline).is_none() {
        return Err(CommandError::new("The pipeline has not loaded yet."));
    }
    let (change, restored) = steps.history.step(to).ok_or_else(|| {
        CommandError::new(match to {
            Move::Undo => "There is nothing to undo.",
            Move::Redo => "There is nothing to redo.",
        })
    })?;
    let mut pipeline = steps.pipelines.get_mut(&pipeline).expect("found above");
    restore(&restored, &mut pipeline, &mut steps.sources);
    if let Ok(mut target) = targets.get_mut(model)
        && target.preview.is_some_and(|step| step >= restored.len())
    {
        target.preview = None;
    }
    Ok(match to {
        Move::Undo => Outcome::Undone { undone: change },
        Move::Redo => Outcome::Redone { redone: change },
    })
}

#[cfg(test)]
mod tests {
    use distill_core::object::{BuiltIn, KindFile, Operation};

    use super::*;

    fn step(name: &str, script: &str) -> StepFile {
        StepFile::of_script(Some(name), script)
    }

    fn steps() -> Vec<StepFile> {
        vec![
            step("grow", "override amount: f32 = 0.0;"),
            step("ripple", "b"),
            step("hollow", "c"),
        ]
    }

    #[test]
    fn undo_and_redo_move_between_the_steps_noted() {
        let id = AssetId::<Pipeline>::default();
        let mut history = History::default();
        let first = steps();
        history.note(id, first.clone(), Actor::You, 0.0);
        let second = first[..2].to_vec();
        history.note(id, second.clone(), Actor::Agent, 1.0);

        assert_eq!(history.to_undo().map(|e| e.by), Some(Actor::Agent));
        let (change, restored) = history.step(Move::Undo).unwrap();
        assert_eq!(
            (change.as_str(), restored),
            ("Removed hollow", first.clone())
        );
        assert!(history.step(Move::Undo).is_none());
        let (_, restored) = history.step(Move::Redo).unwrap();
        assert_eq!(restored, second);
        assert!(history.step(Move::Redo).is_none());
    }

    #[test]
    fn a_new_change_after_undoing_clears_what_could_be_redone() {
        let id = AssetId::<Pipeline>::default();
        let mut history = History::default();
        history.note(id, steps(), Actor::You, 0.0);
        history.note(id, steps()[..2].to_vec(), Actor::You, 1.0);
        history.step(Move::Undo);
        // Putting the restored steps in place is not a change of its own.
        history.note(id, steps(), Actor::You, 1.5);
        assert!(history.to_redo().is_some());
        let mut renamed = steps();
        renamed[0].name = Some("swell".into());
        history.note(id, renamed, Actor::You, 2.0);
        assert!(history.to_redo().is_none());
        assert_eq!(history.entries().count(), 1);
    }

    #[test]
    fn changes_to_one_value_close_together_are_one_change() {
        let id = AssetId::<Pipeline>::default();
        let mut history = History::default();
        let first = steps();
        history.note(id, first.clone(), Actor::You, 0.0);
        let with = |value: f64| {
            let mut steps = first.clone();
            let script = &mut steps[0].script_mut().unwrap().text;
            *script = distill_gpu::set_value(script, "amount", value).unwrap();
            steps
        };
        history.note(id, with(0.1), Actor::You, 1.0);
        history.note(id, with(0.2), Actor::You, 1.5);
        history.note(id, with(0.3), Actor::You, 2.0);
        assert_eq!(history.entries().count(), 1);
        assert_eq!(
            history.to_undo().unwrap().change,
            "Set amount on grow to 0.3"
        );
        // A change that is much later, or by someone else, is a separate one.
        history.note(id, with(0.4), Actor::You, 9.0);
        history.note(id, with(0.5), Actor::Agent, 9.5);
        assert_eq!(history.entries().count(), 3);
        // This was changed back within the same run, so there is nothing left to undo.
        history.note(id, with(0.4), Actor::Agent, 10.0);
        assert_eq!(history.entries().count(), 2);
    }

    #[test]
    fn a_value_dragged_with_a_pause_is_one_change() {
        let id = AssetId::<Pipeline>::default();
        let mut history = History::default();
        let first = steps();
        history.note(id, first.clone(), Actor::You, 0.0);
        let with = |value: f64| {
            let mut steps = first.clone();
            let script = &mut steps[0].script_mut().unwrap().text;
            *script = distill_gpu::set_value(script, "amount", value).unwrap();
            steps
        };
        history.note(id, with(0.1), Actor::You, 1.0);
        for at in 2..20 {
            history.hold(f64::from(at));
        }
        history.note(id, with(0.2), Actor::You, 20.0);
        assert_eq!(history.entries().count(), 1);
        // The value was released, and grabbed again much later.
        history.hold(40.0);
        history.note(id, with(0.3), Actor::You, 40.5);
        assert_eq!(history.entries().count(), 2);
    }

    #[test]
    fn a_name_typed_letter_by_letter_is_one_rename() {
        let id = AssetId::<Pipeline>::default();
        let mut history = History::default();
        let first = steps();
        history.note(id, first.clone(), Actor::You, 0.0);
        for (typed, at) in [("s", 1.0), ("sw", 1.2), ("swe", 1.4), ("swell", 1.7)] {
            let mut renamed = first.clone();
            renamed[0].name = Some(typed.into());
            history.note(id, renamed, Actor::You, at);
        }
        assert_eq!(history.entries().count(), 1);
        assert_eq!(history.to_undo().unwrap().change, "Renamed grow to swell");
    }

    /// A world in which an object with `steps()` is open and recorded, and the handle of its
    /// pipeline.
    fn world_with_object() -> (World, Handle<Pipeline>) {
        let mut world = World::new();
        world.init_resource::<History>();
        world.init_resource::<Time<Real>>();
        let mut sources = Assets::<ScriptSource>::default();
        let mut pipelines = Assets::<Pipeline>::default();
        let pipeline = pipelines.add(crate::object::file::pipeline_of(&steps(), &mut sources));
        world.insert_resource(sources);
        world.insert_resource(pipelines);
        world.init_resource::<crate::object::size::ResultSize>();
        let model = world.spawn(SdfPipeline::new(pipeline.clone())).id();
        world.insert_resource(OpenObject {
            path: None,
            mark: None,
            name: "test".into(),
            source: distill_core::object::SourceFile::Blank(distill_core::WorkBox::default()),
            model_unit: None,
            pipeline: pipeline.clone(),
            saved: Some(crate::object::Saved {
                steps: steps(),
                box_size: None,
                model_unit: None,
            }),
            model,
        });
        world
            .run_system_cached_with(note_changes, Actor::You)
            .unwrap();
        (world, pipeline)
    }

    #[test]
    fn a_change_made_before_a_command_is_not_taken_for_the_commands() {
        let (mut world, pipeline) = world_with_object();
        // An edit settles in the script editor in the same frame as the agent's command.
        let script = world
            .resource::<Assets<Pipeline>>()
            .get(&pipeline)
            .unwrap()
            .steps[1]
            .script()
            .unwrap()
            .clone();
        world
            .resource_mut::<Assets<ScriptSource>>()
            .get_mut(&script)
            .unwrap()
            .text = "b2".into();
        let command = crate::command::Command::SetValue {
            values: vec![distill_protocol::NewValue {
                step: 0,
                name: "amount".into(),
                value: Some(0.5),
                unit: None,
            }],
        };
        crate::command::run_by(&mut world, command, Actor::Agent).unwrap();

        let history = world.resource::<History>();
        let changes: Vec<_> = history
            .entries()
            .map(|(entry, _)| (entry.change.as_str(), entry.by))
            .collect();
        assert_eq!(
            changes,
            [
                ("Edited ripple's script", Actor::You),
                ("Set amount on grow to 0.5", Actor::Agent)
            ]
        );
    }

    #[test]
    fn undo_without_the_pipeline_leaves_the_history_where_it_was() {
        let (mut world, pipeline) = world_with_object();
        let command = crate::command::Command::RemoveStep { step: 2 };
        crate::command::run_by(&mut world, command, Actor::You).unwrap();
        world.resource_mut::<Assets<Pipeline>>().remove(&pipeline);

        let result = world
            .run_system_cached_with(move_history, Move::Undo)
            .unwrap();
        assert!(result.is_err());
        let history = world.resource::<History>();
        assert_eq!(history.to_undo().unwrap().change, "Removed hollow");
        assert!(history.to_redo().is_none());
    }

    #[test]
    fn a_change_made_other_than_by_a_command_is_noted_once_the_frame_ends() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Pipeline>()
            .init_asset::<ScriptSource>()
            .init_resource::<History>()
            .add_systems(PostUpdate, note_other_changes);
        let world = app.world_mut();
        let pipeline = {
            let mut sources = world.resource_mut::<Assets<ScriptSource>>();
            crate::object::file::pipeline_of(&steps(), &mut sources)
        };
        let script = pipeline.steps[0].script().unwrap().clone();
        let pipeline = world.resource_mut::<Assets<Pipeline>>().add(pipeline);
        let model = world.spawn(SdfPipeline::new(pipeline.clone())).id();
        world.insert_resource(OpenObject {
            path: None,
            mark: None,
            name: "test".into(),
            source: distill_core::object::SourceFile::Blank(distill_core::WorkBox::default()),
            model_unit: None,
            pipeline,
            saved: Some(crate::object::Saved {
                steps: steps(),
                box_size: None,
                model_unit: None,
            }),
            model,
        });
        app.update();
        app.update();
        assert!(app.world().resource::<History>().to_undo().is_none());

        // This was typed into the script editor and has settled.
        app.world_mut()
            .resource_mut::<Assets<ScriptSource>>()
            .get_mut(&script)
            .unwrap()
            .text = "a2".into();
        app.update();
        app.update();
        let history = app.world().resource::<History>();
        let undo = history
            .to_undo()
            .map(|entry| (entry.change.as_str(), entry.by));
        assert_eq!(undo, Some(("Edited grow's script", Actor::You)));
    }

    #[test]
    fn another_pipeline_starts_the_record_again() {
        let mut pipelines = Assets::<Pipeline>::default();
        let (one, other) = (
            pipelines.add(Pipeline::default()).id(),
            pipelines.add(Pipeline::default()).id(),
        );
        let mut history = History::default();
        history.note(one, steps(), Actor::You, 0.0);
        history.note(one, steps()[..1].to_vec(), Actor::You, 1.0);
        assert!(history.to_undo().is_some());
        history.note(other, steps()[..2].to_vec(), Actor::You, 2.0);
        assert!(history.to_undo().is_none());
    }

    #[test]
    fn restoring_reuses_the_scripts_that_hold_each_text() {
        let mut sources = Assets::<ScriptSource>::default();
        let mut pipeline = crate::object::file::pipeline_of(&steps(), &mut sources);
        let sources_of = |pipeline: &Pipeline| -> Vec<_> {
            let scripts = pipeline.steps.iter().filter_map(PipelineStep::script);
            scripts.cloned().collect()
        };
        let handles = sources_of(&pipeline);
        let mut target = steps();
        target.swap(0, 2);
        target[1].script_mut().unwrap().text = "b2".into();
        let built_in = KindFile::BuiltIn(BuiltIn::new(Operation::TrueDistances));
        target.insert(
            1,
            StepFile {
                kind: built_in,
                ..target[1].clone()
            },
        );
        target.push(step("base", "e"));
        restore(&target, &mut pipeline, &mut sources);

        let scripts = sources_of(&pipeline);
        assert_eq!(scripts[0], handles[2]);
        assert_eq!(scripts[1], handles[1]);
        assert_eq!(scripts[2], handles[0]);
        assert!(!handles.contains(&scripts[3]));
        assert_eq!(
            crate::object::file::steps_of(&pipeline, &sources).unwrap(),
            target
        );
    }
}
