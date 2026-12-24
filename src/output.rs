//! Writes computed SDFs out of the app: meshes, and PNG slices for a resin 3D printer, for
//! the export commands. Unless given a folder, each export writes into a new numbered
//! folder in `temp/`, under the folder the app runs in, so nothing written before is
//! overwritten.

use std::path::{Path, PathBuf};

use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_bevy::{ReadbackError, SdfData};
use distill_core::{Field, SparseField};

use crate::{command::CommandError, object::OpenObject};

mod export;
mod snapshot;

pub use export::export_mesh;
pub use snapshot::export_slices;

pub struct OutputPlugin;

impl Plugin for OutputPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PickedSliceKind>();
    }
}

/// What the slices show when an export does not say, picked beside the button that writes
/// them.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PickedSliceKind(pub distill_protocol::SliceKind);

/// What to name an export's files: `name` if given, else the open object's name, checked to
/// be a file name and not a path. With several SDFs, each after the first is numbered.
fn export_names(
    name: Option<String>,
    object: Option<&OpenObject>,
    count: usize,
) -> Result<Vec<String>, CommandError> {
    let name = match name {
        Some(name) => {
            let name = name.trim().to_string();
            if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
                return Err(CommandError::new(format!(
                    "\"{name}\" is not a file name: the name is the files' name without a folder."
                )));
            }
            name
        }
        None => object.map_or("model", OpenObject::export_name).to_string(),
    };
    Ok((0..count)
        .map(|index| match index {
            0 => name.clone(),
            _ => format!("{name}-{}", index + 1),
        })
        .collect())
}

/// A computed SDF's entity and its field, read back from the GPU.
type ReadBack = (Entity, SparseField);

/// Every computed SDF's field, read back from the GPU. Refused if none can be read, or there
/// is nothing in any.
fn read_back(
    sdfs: &Query<(Entity, &SdfData)>,
    device: &RenderDevice,
    queue: &RenderQueue,
) -> Result<Vec<ReadBack>, CommandError> {
    let mut read = Vec::new();
    let mut problems = Vec::new();
    for (entity, sdf) in sdfs.iter() {
        match sdf.read_back(device, queue) {
            None => problems.push(format!("{entity} is not computed yet.")),
            Some(Err(ReadbackError::NotWhole)) => problems.push(format!(
                "{entity}'s steps are still being run again; try once they settle."
            )),
            Some(Err(error)) => problems.push(format!("Cannot read the SDF of {entity}: {error}")),
            Some(Ok(field)) => read.push((entity, field)),
        }
    }
    if read.is_empty() {
        let why = if problems.is_empty() {
            "Nothing to export: no object is open.".to_string()
        } else {
            format!("Nothing to export. {}", problems.join(" "))
        };
        return Err(CommandError::new(why));
    }
    for problem in problems {
        warn!("{problem}");
    }
    let empty = |field: &SparseField| {
        let field = Field::sparse(field);
        field.extent(&field.grid.bounds()).is_none()
    };
    if read.iter().all(|(_, field)| empty(field)) {
        return Err(CommandError::new(
            "Nothing to export: the result has no solid in it.",
        ));
    }
    Ok(read)
}

/// `dir`, made if it is not there, or else a new folder in `temp/` for `kind`.
fn output_dir(dir: Option<PathBuf>, kind: &str) -> Result<PathBuf, CommandError> {
    let made = match dir {
        Some(dir) => std::fs::create_dir_all(&dir).map(|()| dir.clone()),
        None => new_output_dir(kind),
    };
    made.map_err(|error| CommandError::new(format!("Cannot make the folder to write to: {error}")))
}

/// A new folder for one press's output, such as `temp/snapshot-003`: the first number not
/// yet taken by `kind`. `temp/` is in the folder the app runs in.
pub(crate) fn new_output_dir(kind: &str) -> std::io::Result<PathBuf> {
    new_numbered_dir(Path::new("temp"), kind)
}

fn new_numbered_dir(parent: &Path, kind: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(parent)?;
    for number in 1.. {
        let dir = parent.join(format!("{kind}-{number:03}"));
        // Creating it, rather than checking first, also claims it.
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    unreachable!("some number is free")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_takes_the_name_given_or_the_objects_numbering_any_after_the_first() {
        assert_eq!(export_names(None, None, 1).unwrap(), ["model"]);
        assert_eq!(
            export_names(Some(" bust ".into()), None, 2).unwrap(),
            ["bust", "bust-2"]
        );
        for name in ["", " ", ".", "..", "out/bust", "out\\bust"] {
            assert!(export_names(Some(name.into()), None, 1).is_err(), "{name}");
        }
    }

    #[test]
    fn each_press_gets_a_folder_of_its_own() {
        let parent = std::env::temp_dir().join(format!("distill-output-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&parent);
        let first = new_numbered_dir(&parent, "snapshot").unwrap();
        let second = new_numbered_dir(&parent, "snapshot").unwrap();
        let export = new_numbered_dir(&parent, "export").unwrap();
        assert_eq!(first, parent.join("snapshot-001"));
        assert_eq!(second, parent.join("snapshot-002"));
        assert_eq!(export, parent.join("export-001"));
        std::fs::remove_dir_all(&parent).unwrap();
    }
}
