//! The open object: a model and its pipeline, opened from an object file, imported from a
//! mesh or started from nothing, and saved as an object file. One object is open at a time. Its scripts and pipeline
//! live only in memory until the object is saved; there are no script or pipeline files to
//! save on their own.

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use distill_bevy::{Pipeline, ScriptSource};

use file::{OBJECT_EXTENSION, ObjectError, ObjectFile, SourceFile, StepFile};
#[cfg(feature = "remote")]
pub(crate) use files::SourceView;
pub(crate) use files::is_object_file;
pub use files::{FileCommand, run_file_command, set_box_size};
pub use history::{Actor, History, Move, move_history, note_changes};
pub use steps::edit_steps;
pub use window::{FileRequest, First, ObjectWindowPlugin};

mod file;
mod files;
mod history;
mod steps;
mod window;

/// The open object and its history, with or without a window.
pub struct ObjectPlugin;

impl Plugin for ObjectPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<History>()
            .add_systems(PostUpdate, history::note_other_changes);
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
    /// The steps as last opened or saved, to tell whether there is anything to save.
    saved: Vec<StepFile>,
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
    #[cfg(feature = "remote")]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// What exports are named by default: the object's file name without its extension,
    /// `cow` for `cow.distill.ron` or `cow.obj`.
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
                .map_or(true, |steps| steps != self.saved)
    }

    fn save(
        &mut self,
        path: PathBuf,
        pipelines: &Assets<Pipeline>,
        sources: &Assets<ScriptSource>,
    ) -> Result<(), ObjectError> {
        let steps = self.steps(pipelines, sources)?;
        let text = ObjectFile::new(self.source.clone(), steps.clone()).write();
        // Written beside and then moved over the old file, so a failed write leaves it whole.
        let partial = path.with_extension("ron.partial");
        std::fs::write(&partial, text)?;
        std::fs::rename(&partial, &path)?;
        self.name = file_name(&path);
        self.path = Some(path);
        self.saved = steps;
        self.saved_size = self.box_size();
        Ok(())
    }
}

/// `name` without its extension: `cow` for `cow.distill.ron` or `cow.obj`.
fn stem(name: &str) -> &str {
    name.strip_suffix(&format!(".{OBJECT_EXTENSION}"))
        .or_else(|| name.rsplit_once('.').map(|(stem, _)| stem))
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
        assert_eq!(stem("cow.distill.ron"), "cow");
        assert_eq!(stem("cow.obj"), "cow");
        assert_eq!(stem("my.cow.obj"), "my.cow");
        assert_eq!(stem("cow"), "cow");
        assert_eq!(stem(".obj"), ".obj");
    }
}
