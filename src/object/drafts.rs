//! The open object's changes not saved, for whatever keeps them safe. It needs to know nothing
//! else of objects, and objects know nothing of it.

use std::path::PathBuf;

use bevy::{ecs::system::SystemParam, prelude::*};
use distill_core::object::ObjectFile;
use web_time::SystemTime;

use super::{ObjectError, OpenObject, files::Models, window::Waiting};

/// An object as it is at one moment, with what it takes to open it again just so.
#[derive(Clone, Debug)]
pub struct Draft {
    /// What it is called: its file's name, or what it was imported from.
    pub name: String,
    /// Where it is saved; `None` if it never was.
    pub path: Option<PathBuf>,
    pub file: ObjectFile,
}

impl Draft {
    /// Whether it is as `other` is, at no more cost for a large mesh.
    pub fn is(&self, other: &Self) -> bool {
        self.name == other.name
            && self.path == other.path
            && self.file.steps == other.file.steps
            && self.file.source.is(&other.file.source)
    }
}

/// Asks to open a draft in place of the open object.
#[derive(Message, Clone)]
pub(super) struct RestoreDraft {
    pub(super) draft: Draft,
    /// When its changes were as they are in it.
    pub(super) taken: SystemTime,
}

/// What came of the draft last asked for, once it is known.
#[derive(Message)]
pub struct DraftAnswered {
    /// Whether it was opened, or the user would rather keep the open object.
    pub is_open: bool,
}

/// Taking and restoring drafts of the open object.
#[derive(SystemParam)]
pub struct Drafts<'w, 's> {
    object: Option<Res<'w, OpenObject>>,
    models: Models<'w, 's>,
    restore: MessageWriter<'w, RestoreDraft>,
    waiting: Waiting<'w>,
}

impl Drafts<'_, '_> {
    /// The open object as it is, with what is still being typed, if it has changes not saved.
    /// Fails if it cannot be read yet, when it may have.
    pub fn unsaved(&self) -> Result<Option<Draft>, ObjectError> {
        match self.object.as_deref() {
            Some(object) => self.models.unsaved_draft(object),
            None => Ok(None),
        }
    }

    /// Whether the window is waiting on the user, so that a draft asked for would wait too.
    pub fn must_wait(&self) -> bool {
        self.waiting.is_waiting()
    }

    /// Opens `draft`, as it was when `taken`, in place of the open object, its changes still
    /// not saved. The user is first asked about changes that would be lost. [`DraftAnswered`]
    /// says what came of it; until then, no other is to be asked for.
    pub fn restore(&mut self, draft: Draft, taken: SystemTime) {
        self.restore.write(RestoreDraft { draft, taken });
    }
}
