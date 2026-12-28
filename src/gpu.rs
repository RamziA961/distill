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

/// Says on the page why the app stopped, if the GPU reports an error. Bevy then ends the app. On
/// a desktop, that closes the window. In a browser, the last picture would stay, and the app would
/// look frozen.
#[cfg(target_family = "wasm")]
pub fn say_why_it_stopped(app: &mut App) {
    use bevy::render::error_handler::{ErrorType, RenderErrorHandler};

    app.insert_resource(RenderErrorHandler(|error, main_world, render_world| {
        let is_full = matches!(error.ty, ErrorType::OutOfMemory);
        let details = format!("{:?}: {}", error.ty, error.description);
        // A page other than ours may not have this function.
        if page::stopped(is_full, &details).is_err() {
            error!("The page cannot show why the app stopped.");
        }
        (RenderErrorHandler::default().0)(error, main_world, render_world)
    }));
}

#[cfg(target_family = "wasm")]
mod page {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        /// The function in `web/start.mjs` that covers the page.
        #[wasm_bindgen(catch, js_namespace = globalThis, js_name = distillStopped)]
        pub fn stopped(is_full: bool, details: &str) -> Result<(), JsValue>;
    }
}
