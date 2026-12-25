//! The open object's changes not saved, for whatever keeps them safe. It needs to know nothing
//! else of objects, and objects know nothing of it. A browser has nothing that does yet.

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

#[cfg_attr(target_family = "wasm", allow(dead_code))]
impl Draft {
    /// Whether it is as `other` is, at no more cost for a large mesh.
    pub fn is(&self, other: &Self) -> bool {
        self.name == other.name
            && self.path == other.path
            && self.file.steps == other.file.steps
            && self.file.source.is(&other.file.source)
    }
}

/// Taking and restoring drafts of the open object.
#[derive(SystemParam)]
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub struct Drafts<'w, 's> {
    object: Option<Res<'w, OpenObject>>,
    models: Models<'w, 's>,
}

#[cfg_attr(target_family = "wasm", allow(dead_code))]
impl Drafts<'_, '_> {
    /// The open object as it is, with what is still being typed, if it has changes not saved.
    /// Fails if it cannot be read yet, when it may have.
    pub fn unsaved(&self) -> Result<Option<Draft>, ObjectError> {
        match self.object.as_deref() {
            Some(object) => self.models.unsaved_draft(object),
            None => Ok(None),
        }
    }

    /// Opens `draft` in place of the open object, its changes still not saved.
    pub fn restore(&mut self, draft: Draft) {
        self.models.replace(self.object.as_deref(), draft, false);
    }
}
