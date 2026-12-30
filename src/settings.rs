//! The user's settings in this window: where they are kept, and the grid that follows them. Agents
//! and the page on which the user changes the settings read them from here too.

use std::{io, sync::Arc};

use bevy::{prelude::*, window::WindowFocused};
use distill_bevy::VoxelResolution;
use distill_settings::{Settings, SettingsPlace};

#[cfg(target_family = "wasm")]
mod browser;

/// Where the user's settings are kept, if there is a place for them.
pub fn users_place() -> Option<Arc<dyn SettingsPlace>> {
    #[cfg(target_family = "wasm")]
    let place = Some(browser::SiteStorage);
    #[cfg(not(target_family = "wasm"))]
    let place = distill_local::settings::SettingsFile::users();
    place.map(|place| Arc::new(place) as _)
}

/// Uses the settings that are kept in `place`.
pub struct SettingsPlugin {
    pub place: Arc<dyn SettingsPlace>,
}

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Stored(self.place.clone())).add_systems(
            // Before anything is voxelized, so that this does not have to happen twice.
            PreUpdate,
            set_detail.run_if(resource_changed::<Stored>.or_eager(on_message::<WindowFocused>)),
        );
    }
}

/// The settings as they are stored. They are read again each time, because another window may have
/// changed them. Bevy sees this resource as changed when this window has changed them.
#[derive(Resource)]
pub struct Stored(Arc<dyn SettingsPlace>);

impl Stored {
    /// The settings as they are now.
    pub fn read(&self) -> io::Result<Settings> {
        self.0.read()
    }

    /// Saves what differs between `before` and `after`, and returns the settings as they are then.
    pub fn change(&mut self, before: &Settings, after: &Settings) -> io::Result<Settings> {
        self.0.change(before, after)
    }

    /// Whether agents can use the app. They cannot if the settings cannot be read, because the
    /// user may have turned them off.
    #[cfg(not(target_family = "wasm"))]
    pub fn agents(&self) -> bool {
        self.read().is_ok_and(|settings| settings.agents.enabled)
    }
}

/// Gives the grid the detail that is set. This happens when the app starts, when this window
/// changes the settings, and when the user comes back to it, perhaps from changing them in another
/// one. If the settings cannot be read, the detail stays as it is.
fn set_detail(stored: Res<Stored>, mut resolution: ResMut<VoxelResolution>) {
    if let Ok(settings) = stored.read() {
        resolution.set_if_neq(VoxelResolution(settings.grid.detail));
    }
}

#[cfg(test)]
mod tests {
    use distill_core::MAX_AXIS_VOXELS;
    use distill_settings::Grid;

    use super::*;

    /// The crate with the settings cannot see the grid, so nothing else compares them.
    #[test]
    fn the_details_suit_the_grid() {
        let default = Grid::default().detail;
        assert_eq!(VoxelResolution(default), VoxelResolution::default());
        assert!(Grid::DETAILS.contains(&default));
        assert!(Grid::DETAILS.iter().all(|detail| *detail < MAX_AXIS_VOXELS));
    }
}
