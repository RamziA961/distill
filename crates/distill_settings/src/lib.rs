//! The user's settings: what can be set, what the defaults are, and how all of it is written.
//!
//! Where the settings are kept differs: on a computer they are in a file, and in a browser in the
//! storage that it has for each website. Each of these is a [`SettingsPlace`], which only has to
//! know how to get the text that is there, and how to replace it. This keeps them in memory:
//!
//! ```
//! use std::{io, sync::Mutex};
//!
//! use distill_settings::{Change, Settings, SettingsPlace};
//!
//! struct Memory(Mutex<Option<Vec<u8>>>);
//!
//! impl SettingsPlace for Memory {
//!     fn text(&self) -> io::Result<Option<Vec<u8>>> {
//!         Ok(self.0.lock().unwrap().clone())
//!     }
//!
//!     fn replace(&self, change: &Change) -> io::Result<Vec<u8>> {
//!         let mut kept = self.0.lock().unwrap();
//!         let text = change(kept.as_deref())?;
//!         *kept = Some(text.clone());
//!         Ok(text)
//!     }
//! }
//!
//! # fn main() -> io::Result<()> {
//! let place = Memory(Mutex::new(None));
//! let before = place.read()?;
//! assert_eq!(before, Settings::default());
//! let mut after = before.clone();
//! after.grid.detail = 1024;
//! place.change(&before, &after)?;
//! assert_eq!(place.read()?, after);
//! # Ok(())
//! # }
//! ```

pub use place::{Change, SettingsPlace};

mod format;
mod place;

/// All settings, in a group for each topic. `format` alone knows how they are written, now and in
/// earlier versions of distill.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    /// The grid of voxels that holds the model.
    pub grid: Grid,
    /// What agents can do.
    pub agents: Agents,
}

/// The grid of voxels that holds the model.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    /// How fine the grid is. It has about as many voxels as a cube with this many along each side.
    /// This is always between the first and the last of [`Self::DETAILS`].
    pub detail: u32,
}

impl Grid {
    /// The details to choose from. Voxels are only stored near the surface, so each of these takes
    /// about four times as much memory as the one before.
    pub const DETAILS: [u32; 6] = [64, 128, 256, 512, 1024, 2048];
}

impl Default for Grid {
    fn default() -> Self {
        Self { detail: 512 }
    }
}

/// What agents, and scripts that call the app, can do.
#[derive(Clone, Debug, PartialEq)]
pub struct Agents {
    /// Whether they can use the app at all.
    pub enabled: bool,
    /// How many windows can be open before agents cannot open another. All windows count, but
    /// the user can always open more.
    pub max_windows: usize,
}

impl Default for Agents {
    fn default() -> Self {
        Self {
            enabled: true,
            max_windows: 4,
        }
    }
}
