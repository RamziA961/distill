//! The open object's changes not saved, for whatever keeps them safe. It needs to know nothing
//! else of objects, and objects know nothing of it.

use std::path::PathBuf;

use bevy::{ecs::system::SystemParam, prelude::*};
use distill_core::object::ObjectFile;

use super::{ObjectError, OpenObject, files::Models};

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

/// Asks to open this in place of the open object, which may first ask about that one's changes.
#[derive(Message)]
pub(super) struct RestoreDraft(pub(super) Draft);

/// The draft last asked for was opened: its changes are the open object's.
#[derive(Message)]
pub struct DraftRestored;

/// Taking and restoring drafts of the open object.
#[derive(SystemParam)]
pub struct Drafts<'w, 's> {
    object: Option<Res<'w, OpenObject>>,
    models: Models<'w, 's>,
    restore: MessageWriter<'w, RestoreDraft>,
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

    /// Opens `draft` in place of the open object, its changes still not saved, unless the user
    /// would rather keep changes to that one. [`DraftRestored`] says once it is open.
    pub fn restore(&mut self, draft: Draft) {
        self.restore.write(RestoreDraft(draft));
    }
}
