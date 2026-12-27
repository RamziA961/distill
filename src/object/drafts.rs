//! The unsaved changes of the open object, for the code that keeps them safe. That code does not
//! need to know anything else about objects, and objects know nothing about it.

use std::path::PathBuf;

use bevy::{ecs::system::SystemParam, prelude::*};
use distill_core::object::ObjectFile;
use web_time::SystemTime;

use super::{ObjectError, OpenObject, files::Models, window::Waiting};

/// An object at a certain moment, with everything that is needed to open it again in exactly
/// that state.
#[derive(Clone, Debug)]
pub struct Draft {
    /// The object's name. This is the name of its file, or of the file that it was imported
    /// from.
    pub name: String,
    /// Where the object is saved, or `None` if it never was.
    pub path: Option<PathBuf>,
    pub file: ObjectFile,
}

impl Draft {
    /// Whether the two drafts are the same. This is no slower for a large mesh.
    pub fn is(&self, other: &Self) -> bool {
        // Everything is named here, so that this does not compile if an object gets another part
        // that is not compared. A change to that part would be missing from the recovery copy.
        let Self { name, path, file } = self;
        let ObjectFile {
            steps,
            source,
            model_unit,
        } = file;
        *name == other.name
            && *path == other.path
            && *steps == other.file.steps
            && *model_unit == other.file.model_unit
            && source.is(&other.file.source)
    }
}

/// Asks to open a draft in place of the open object.
#[derive(Message, Clone)]
pub(super) struct RestoreDraft {
    pub(super) draft: Draft,
    /// The time at which the object was in the state of the draft.
    pub(super) taken: SystemTime,
}

/// What happened to the draft that was last asked for, once this is known.
#[derive(Message)]
pub struct DraftAnswered {
    /// Whether the draft was opened. If not, the user preferred to keep the open object.
    pub is_open: bool,
}

/// Creates and restores drafts of the open object.
#[derive(SystemParam)]
pub struct Drafts<'w, 's> {
    object: Option<Res<'w, OpenObject>>,
    models: Models<'w, 's>,
    restore: MessageWriter<'w, RestoreDraft>,
    waiting: Waiting<'w>,
}

impl Drafts<'_, '_> {
    /// The open object in its current state, including what is still being typed, if it has
    /// unsaved changes. Fails if the object cannot be read yet, because it is then unknown
    /// whether it has any.
    pub fn unsaved(&self) -> Result<Option<Draft>, ObjectError> {
        match self.object.as_deref() {
            Some(object) => self.models.unsaved_draft(object),
            None => Ok(None),
        }
    }

    /// Whether the window is waiting for the user. If a draft were asked for now, it would have
    /// to wait too.
    pub fn must_wait(&self) -> bool {
        self.waiting.is_waiting()
    }

    /// Opens `draft`, which is from the time `taken`, in place of the open object. Its changes
    /// still count as unsaved. If other changes would be lost, the user is asked first.
    /// [`DraftAnswered`] says what happened, and no other draft may be asked for until then.
    pub fn restore(&mut self, draft: Draft, taken: SystemTime) {
        self.restore.write(RestoreDraft { draft, taken });
    }
}
