//! Writes computed SDFs out of the app: meshes on E, PNG slices on C (Shift+C cycles what
//! the slices show), both into `temp/`.

use bevy::prelude::*;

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
            ),
        );
    }
}

/// The folder snapshots and exports are written to, created if missing.
fn output_dir() -> std::io::Result<std::path::PathBuf> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("temp");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}
