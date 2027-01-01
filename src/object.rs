//! The open object: a model and its pipeline. It can be opened from an object file, imported
//! from a mesh, or started empty, and is saved as an object file. Only one object is open at a
//! time. Its scripts and its pipeline only exist in memory until the object is saved. They have
//! no files of their own.

use std::path::{Path, PathBuf};

use bevy::{ecs::system::SystemParam, prelude::*, render::renderer::RenderDevice};
use distill_bevy::{
    Pipeline, PipelineStatus, PipelineStep, ScriptModules, ScriptSource, SdfPipeline,
};
use distill_core::{
    ModelUnit,
    object::{ObjectFile, PipelineFile, SourceFile},
};

pub use drafts::{Draft, DraftAnswered, Drafts, RestoreDraft};
pub use editing::{Editing, EditingPlugin, OpenText, TextOf, settle_typing};
use file::ObjectError;
pub use file::import;

use crate::{
    error::UserError,
    files::{Mark, Writer},
};
pub use files::{
    FileCommand, Models, NewObject, cannot_show, failure, is_object_file, not_started,
    replace_open, save, save_open, set_box_size,
};
pub use history::{Actor, History, Move, move_history, note_changes};
pub use size::{Extent, ModelSize, along, set_size};
pub use steps::{
    NewStep, StepEdit, add_module, add_step, edit_steps, preview_step, remove_module,
    rename_module, set_module, set_script, set_values,
};

mod drafts;
mod editing;
pub mod examples;
mod file;
mod files;
mod history;
pub mod operation;
pub mod ready_made;
mod size;
mod steps;

/// The open object and its history, with or without a window.
pub struct ObjectPlugin;

impl Plugin for ObjectPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<History>()
            .init_resource::<size::ResultSize>()
            .add_systems(PostUpdate, history::note_other_changes)
            .add_systems(
                Last,
                // There is no GPU device in tests that run without one.
                size::measure_result.run_if(resource_exists::<RenderDevice>),
            );
    }
}

/// Notices changes to the steps of the open object, their scripts and their modules, whoever makes
/// them.
#[derive(SystemParam)]
pub struct StepEvents<'w, 's> {
    pipelines: MessageReader<'w, 's, AssetEvent<Pipeline>>,
    scripts: MessageReader<'w, 's, AssetEvent<ScriptSource>>,
    modules: MessageReader<'w, 's, AssetEvent<ScriptModules>>,
}

impl StepEvents<'_, '_> {
    /// Whether something changed since the last time that this was asked.
    pub fn any(&mut self) -> bool {
        // Read all of each, so that nothing is left for the next frame.
        let steps = self.pipelines.read().count() + self.scripts.read().count();
        steps + self.modules.read().count() > 0
    }
}

/// Whether the steps of the open object have settled: all of them have run, as they are now.
pub fn settled(world: &mut World) -> bool {
    let mut statuses = world.query::<&PipelineStatus>();
    let mut statuses = statuses.iter(world).peekable();
    statuses.peek().is_some() && statuses.all(PipelineStatus::is_settled)
}

/// Whether an object is open whose steps have not settled.
pub fn is_running(world: &mut World) -> bool {
    let has_steps = world.query::<&SdfPipeline>().iter(world).next().is_some();
    has_steps && !settled(world)
}

/// Fails if one of `steps` is broken, as `status` says. The model is then not what they make, so
/// nothing that lasts may be based on it, such as a file or the model's size.
pub fn refuse_broken(status: &PipelineStatus, steps: &[PipelineStep]) -> Result<(), UserError> {
    let broken = status
        .broken()
        .find_map(|step| Some((step, steps.get(step)?)));
    broken.map_or(Ok(()), |(index, step)| {
        Err(UserError::new(format!(
            "Step {} has an error, so the model is not what the steps make. Fix the step or \
             switch it off first.",
            step.numbered(index)
        )))
    })
}

/// The object that is being edited.
#[derive(Resource)]
pub struct OpenObject {
    /// Where the object is saved, or `None` if it has not been saved yet.
    path: Option<PathBuf>,
    /// The contents of the file at `path` when it was last opened or saved here.
    mark: Option<Mark>,
    /// The name that the window's title shows, which is the object's file name.
    name: String,
    source: SourceFile,
    model_unit: Option<ModelUnit>,
    pipeline: Handle<Pipeline>,
    /// The modules that the scripts of the steps can import from.
    modules: Handle<ScriptModules>,
    /// What was last opened or saved, to tell whether there is anything to save. If this is
    /// `None`, there always is, as for an object that has been restored.
    saved: Option<Saved>,
    model: Entity,
}

/// What the user can change about an object, as it was last opened or saved.
struct Saved {
    pipeline: PipelineFile,
    /// The size of the work box, if there is no mesh.
    box_size: Option<f32>,
    model_unit: Option<ModelUnit>,
}

impl OpenObject {
    /// The steps and the modules, as they are written in a file.
    fn pipeline_file(
        &self,
        pipelines: &Assets<Pipeline>,
        sources: &Assets<ScriptSource>,
        modules: &Assets<ScriptModules>,
    ) -> Result<PipelineFile, ObjectError> {
        let modules = modules.get(&self.modules);
        Ok(PipelineFile {
            steps: match pipelines.get(&self.pipeline) {
                Some(pipeline) => file::steps_of(pipeline, sources)?,
                None => Vec::new(),
            },
            modules: modules.ok_or(ObjectError::ModulesNotLoaded)?.0.clone(),
        })
    }

    /// A script with this text, for a step of the object.
    fn script(&self, text: impl Into<String>) -> ScriptSource {
        ScriptSource::new(text).with_modules(self.modules.clone())
    }

    /// The object's modules.
    pub fn modules(&self) -> &Handle<ScriptModules> {
        &self.modules
    }

    /// The name that the window's title shows, which is the object's file name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Where the object is saved, or `None` if it has not been saved yet.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The default name for files that are made from the object. This is its file name without
    /// the extension: `cow` for `cow.distill` or `cow.obj`.
    pub fn export_name(&self) -> &str {
        stem(&self.name)
    }

    /// The entity on which the pipeline runs. There is a new one whenever the mesh or the work
    /// box is replaced.
    pub fn model(&self) -> Entity {
        self.model
    }

    /// The size of the box in which the object is worked on, if it has no mesh.
    pub fn box_size(&self) -> Option<f32> {
        self.source.box_size()
    }

    /// The object's pipeline, once it has loaded.
    pub fn pipeline<'a>(&self, pipelines: &'a Assets<Pipeline>) -> Option<&'a Pipeline> {
        pipelines.get(&self.pipeline)
    }

    /// How long a model unit is, if the user has set the model's size.
    pub fn model_unit(&self) -> Option<ModelUnit> {
        self.model_unit
    }

    /// Whether the object, whose steps and modules are now `pipeline`, differs from what was last
    /// saved.
    fn differs_from_saved(&self, pipeline: &PipelineFile) -> bool {
        self.saved.as_ref().is_none_or(|saved| {
            saved.pipeline != *pipeline
                || saved.box_size != self.box_size()
                || saved.model_unit != self.model_unit
        })
    }

    /// Whether the object has changes that would be lost if it were closed.
    pub fn unsaved(
        &self,
        pipelines: &Assets<Pipeline>,
        sources: &Assets<ScriptSource>,
        modules: &Assets<ScriptModules>,
    ) -> bool {
        self.pipeline_file(pipelines, sources, modules)
            .map_or(true, |pipeline| self.differs_from_saved(&pipeline))
    }

    fn save(
        &mut self,
        path: PathBuf,
        writer: &Writer,
        pipelines: &Assets<Pipeline>,
        sources: &Assets<ScriptSource>,
        modules: &Assets<ScriptModules>,
    ) -> Result<(), ObjectError> {
        let pipeline = self.pipeline_file(pipelines, sources, modules)?;
        let source = self.source.clone();
        let file = ObjectFile {
            pipeline,
            source,
            model_unit: self.model_unit,
        };
        let contents = file.write()?;
        let mark = writer.write(&path, |out| out.write_all(&contents))?;
        self.name = file_name(&path);
        self.path = Some(path);
        self.mark = Some(mark);
        self.saved = Some(Saved {
            pipeline: file.pipeline,
            box_size: self.box_size(),
            model_unit: self.model_unit,
        });
        Ok(())
    }
}

/// `name` without its extension: `cow` for `cow.distill` or `cow.obj`.
fn stem(name: &str) -> &str {
    name.rsplit_once('.')
        .map(|(stem, _)| stem)
        .filter(|stem| !stem.is_empty())
        .unwrap_or(name)
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Saving it without them would lose them.
    #[test]
    fn an_object_whose_modules_are_missing_cannot_be_written() {
        let mut modules = Assets::<ScriptModules>::default();
        let wheel = ScriptModules([("wheel".to_string(), "fn rim() {}".to_string())].into());
        let object = OpenObject {
            path: None,
            mark: None,
            name: "test".into(),
            source: SourceFile::Blank(distill_core::WorkBox::default()),
            model_unit: None,
            pipeline: Handle::default(),
            modules: modules.add(wheel.clone()),
            saved: None,
            model: Entity::PLACEHOLDER,
        };
        let file = |modules| object.pipeline_file(&Assets::default(), &Assets::default(), modules);
        assert_eq!(file(&modules).unwrap().modules, wheel.0);
        assert!(matches!(
            file(&Assets::default()),
            Err(ObjectError::ModulesNotLoaded)
        ));
    }

    #[test]
    fn exports_are_named_after_the_file_without_its_extension() {
        assert_eq!(stem("cow.distill"), "cow");
        assert_eq!(stem("cow.obj"), "cow");
        assert_eq!(stem("my.cow.obj"), "my.cow");
        assert_eq!(stem("cow"), "cow");
        assert_eq!(stem(".obj"), ".obj");
    }
}
