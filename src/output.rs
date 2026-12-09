//! Writes computed SDFs out of the app: meshes on E, PNG slices on C (Shift+C cycles what
//! the slices show). Each press writes into a new numbered folder in `temp/`, under the
//! folder the app runs in, so nothing written before is overwritten.

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use bevy_egui::input::egui_wants_any_keyboard_input;

mod export;
mod snapshot;

use snapshot::SnapshotType;

pub struct OutputPlugin;

impl Plugin for OutputPlugin {
    fn build(&self, app: &mut App) {
        app.init_state::<SnapshotType>().add_systems(
            Update,
            (
                snapshot::snapshotter,
                snapshot::cycle_snapshot_type,
                export::export_meshes,
            )
                // Typing in the editor presses none of these keys.
                .run_if(not(egui_wants_any_keyboard_input)),
        );
    }
}

/// A new folder for one press's output, such as `temp/snapshot-003`: the first number not
/// yet taken by `kind`. `temp/` is in the folder the app runs in.
fn new_output_dir(kind: &str) -> std::io::Result<PathBuf> {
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
