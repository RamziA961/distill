//! How the app sets up the GPU.

use bevy::{
    prelude::*,
    render::{
        RenderPlugin,
        settings::{MemoryHints, RenderCreation, WgpuSettings},
    },
};

/// Bevy's render plugin, taking GPU memory in small blocks. A block is given back only once
/// all in it is freed, and a resize replaces fields of hundreds of MB: with wgpu's default,
/// blocks of up to 256 MB, a few small buffers kept over 600 MB from being given back.
pub fn render_plugin() -> RenderPlugin {
    RenderPlugin {
        render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
            memory_hints: MemoryHints::MemoryUsage,
            ..default()
        })),
        ..default()
    }
}
