//! How the app sets up the GPU, and what it tells the web page about it: when the first picture is
//! drawn, and why the app stopped if the GPU fails.

use bevy::{
    prelude::*,
    render::{
        RenderPlugin,
        renderer::RenderAdapter,
        settings::{MemoryHints, RenderCreation, WgpuSettings},
    },
};
use distill_bevy::BrickBudget;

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

/// Lets fields use as much memory as suits the user's graphics card.
pub struct MemoryPlugin;

impl Plugin for MemoryPlugin {
    fn build(&self, _: &mut App) {}

    // There is no graphics card before this.
    fn finish(&self, app: &mut App) {
        if let Some(adapter) = app.world().get_resource::<RenderAdapter>() {
            let budget = BrickBudget::of_card(adapter);
            info!("A field may use {} MiB of graphics memory.", budget.0 >> 20);
            app.insert_resource(budget);
        }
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

/// Tells the page how far the start is, and when the first complete picture is drawn, so that it
/// can take away its cover.
/// Until then, the canvas is empty or lacks whatever still waits for a shader.
#[cfg(target_family = "wasm")]
pub fn say_when_it_draws(app: &mut App) {
    use bevy::render::{Render, RenderApp, RenderSystems};

    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        render_app.add_systems(Render, watch_first_frames.after(RenderSystems::Render));
    }
}

/// How many frames in a row must have had all their pipelines. Drawing a frame can ask for more
/// pipelines, which only count as waiting from the next frame on.
#[cfg(target_family = "wasm")]
const COMPLETE_FRAMES: u32 = 3;

/// Counts frames whose pipelines were all there. After enough of them, waits for the GPU to finish,
/// as browsers go on compiling a pipeline after they have handed it out.
#[cfg(target_family = "wasm")]
fn watch_first_frames(
    pipelines: Res<bevy::render::render_resource::PipelineCache>,
    queue: Res<bevy::render::renderer::RenderQueue>,
    mut complete: Local<u32>,
    mut has_begun: Local<bool>,
) {
    if *complete >= COMPLETE_FRAMES {
        return;
    }
    // The GPU only finishes the first frame once the browser has compiled what was asked for so far.
    if !*has_begun {
        *has_begun = true;
        // A page other than ours may not have this function, so errors are ignored.
        _ = page::reached("preparing");
        queue.on_submitted_work_done(|| _ = page::reached("drawing"));
    }
    let is_complete =
        pipelines.pipelines().next().is_some() && pipelines.waiting_pipelines().next().is_none();
    *complete = if is_complete { *complete + 1 } else { 0 };
    if *complete == COMPLETE_FRAMES {
        queue.on_submitted_work_done(|| _ = page::reached("drawn"));
    }
}

#[cfg(target_family = "wasm")]
mod page {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        /// The function in `web/start.mjs` that covers the page.
        #[wasm_bindgen(catch, js_namespace = globalThis, js_name = distillStopped)]
        pub fn stopped(is_full: bool, details: &str) -> Result<(), JsValue>;

        /// The function in `web/start.mjs` that moves on to a stage of the start.
        #[wasm_bindgen(catch, js_namespace = globalThis, js_name = distillReached)]
        pub fn reached(stage: &str) -> Result<(), JsValue>;
    }
}
