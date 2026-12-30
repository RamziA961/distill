//! The user's settings: what can be set, what the defaults are, and how all of it is written.
//!
//! This does not know where the settings are kept, because that differs: on a computer they are in
//! a file, and in a browser in the storage that it has for each website. Whoever keeps them hands
//! over the text that is there, and gets the text to put in its place:
//!
//! ```
//! use distill_settings::{Settings, Stored};
//!
//! # fn main() -> std::io::Result<()> {
//! let before = Settings::default();
//! let mut after = before.clone();
//! after.grid.detail = 1024;
//! // Nothing is stored yet.
//! let text = Stored::changed(None, &before, &after)?.text()?;
//! assert_eq!(Stored::read(Some(&text))?.settings()?, after);
//! # Ok(())
//! # }
//! ```

pub use format::Stored;

mod format;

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
