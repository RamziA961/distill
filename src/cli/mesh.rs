//! Commands for mesh files. They need neither a window nor a GPU.

use std::path::Path;

use bevy::tasks::block_on;
use distill_core::object::SourceFile;

use crate::{object::import, output::check_mesh};

/// Checks the mesh in `file`, and returns the answer as one line of JSON.
pub fn check(file: &Path) -> Result<String, String> {
    let cannot = |why: &dyn std::fmt::Display| format!("Cannot check {}: {why}", file.display());
    let bytes = std::fs::read(file).map_err(|error| cannot(&error))?;
    let (source, _) = import(file, bytes).map_err(|error| cannot(&error))?;
    let SourceFile::Mesh(mesh) = source else {
        return Err(cannot(&"it has no mesh"));
    };
    serde_json::to_string(&block_on(check_mesh(&mesh))).map_err(|error| cannot(&error))
}
