//! How the app sets up the GPU.

use bevy::{
    prelude::*,
    render::{
        RenderPlugin,
        settings::{MemoryHints, RenderCreation, WgpuSettings},
    },
};

/// Bevy's render plugin, set up to allocate GPU memory in small blocks. A block is only given
/// back once everything in it has been freed. Changing the resolution replaces fields of
/// hundreds of MB. With wgpu's default, where blocks can be as large as 256 MB, a few small
/// buffers prevented over 600 MB from being given back.
pub fn render_plugin() -> RenderPlugin {
    RenderPlugin {
        render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
            memory_hints: MemoryHints::MemoryUsage,
            ..default()
        })),
        ..default()
    }
}
