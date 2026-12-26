//! The open object: a model and its pipeline, opened from an object file, imported from a
//! mesh or started from nothing, and saved as an object file. One object is open at a time. Its scripts and pipeline
//! live only in memory until the object is saved; there are no script or pipeline files to
//! save on their own.

use std::path::{Path, PathBuf};

use bevy::{prelude::*, render::renderer::RenderDevice};
use distill_bevy::{Pipeline, ScriptSource};
use distill_core::object::{ObjectFile, SourceFile, StepFile};

pub use drafts::{Draft, DraftRestored, Drafts};
use file::ObjectError;
pub(crate) use files::is_object_file;
pub use files::{FileCommand, run_file_command, set_box_size};
pub use history::{Actor, History, Move, move_history, note_changes};
pub use size::{Extent, ModelSize};
pub use steps::edit_steps;
pub use window::{FileRequest, First, ObjectWindowPlugin};

mod drafts;
mod file;
mod files;
mod history;
mod size;
mod steps;
mod window;

/// The open object and its history, with or without a window.
pub struct ObjectPlugin;

impl Plugin for ObjectPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<History>()
            .init_resource::<size::ResultSize>()
            .add_systems(PostUpdate, history::note_other_changes)
            .add_systems(
                Last,
                // There is none in tests without a GPU.
                size::measure_result.run_if(resource_exists::<RenderDevice>),
            );
    }
}

/// The object being edited.
#[derive(Resource)]
pub struct OpenObject {
    /// Where the object is saved; `None` until it is.
    path: Option<PathBuf>,
    /// What the window's title calls it: its file name.
    name: String,
    source: SourceFile,
    pipeline: Handle<Pipeline>,
    /// The steps as last opened or saved, to tell whether there is anything to save; `None` if
    /// there is whatever they are, as in an object restored.
    saved: Option<Vec<StepFile>>,
    /// The work box's size as last opened or saved, if there is no mesh.
    saved_size: Option<f32>,
    model: Entity,
}

impl OpenObject {
    fn steps(
        &self,
        pipelines: &Assets<Pipeline>,
        sources: &Assets<ScriptSource>,
    ) -> Result<Vec<StepFile>, ObjectError> {
        match pipelines.get(&self.pipeline) {
            Some(pipeline) => file::steps_of(pipeline, sources),
            None => Ok(Vec::new()),
        }
    }

    /// What the window's title calls the object: its file name.
    #[cfg(feature = "remote")]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Where the object is saved; `None` until it is.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// What files made from it are named by default: the object's file name without its extension,
    /// `cow` for `cow.distill` or `cow.obj`.
    pub fn export_name(&self) -> &str {
        stem(&self.name)
    }

    /// The entity its pipeline runs on, a new one whenever its mesh or work box is replaced.
    pub fn model(&self) -> Entity {
        self.model
    }

    /// The size of the box it is worked on in, if it has no mesh.
    pub fn box_size(&self) -> Option<f32> {
        self.source.box_size()
    }

    pub fn unsaved(&self, pipelines: &Assets<Pipeline>, sources: &Assets<ScriptSource>) -> bool {
        self.box_size() != self.saved_size
            || self
                .steps(pipelines, sources)
                .map_or(true, |steps| Some(steps) != self.saved)
    }

    fn save(
        &mut self,
        path: PathBuf,
        pipelines: &Assets<Pipeline>,
        sources: &Assets<ScriptSource>,
    ) -> Result<(), ObjectError> {
        let steps = self.steps(pipelines, sources)?;
        let source = self.source.clone();
        let file = ObjectFile { steps, source };
        crate::files::replace(&path, &file.write()?)?;
        self.name = file_name(&path);
        self.path = Some(path);
        self.saved = Some(file.steps);
        self.saved_size = self.box_size();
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

    #[test]
    fn exports_are_named_after_the_file_without_its_extension() {
        assert_eq!(stem("cow.distill"), "cow");
        assert_eq!(stem("cow.obj"), "cow");
        assert_eq!(stem("my.cow.obj"), "my.cow");
        assert_eq!(stem("cow"), "cow");
        assert_eq!(stem(".obj"), ".obj");
    }
}
