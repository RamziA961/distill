//! Shaders that are only compiled once something needs them.
//!
//! Compiling shaders takes a browser seconds on some computers, and nothing is drawn in the
//! meantime. The app opens with an empty scene, which needs none of the shaders that make models.
//! So they are not compiled when the app starts, but the first time that a job uses them.
//!
//! Even then, a job first waits for two frames. The app can draw in these what the user is waiting
//! for, before the picture freezes. One frame is not enough, because letters that were not drawn
//! before only reach the GPU in the next one.

use std::sync::{Arc, OnceLock};

use bevy::{
    prelude::*,
    render::{RenderApp, renderer::RenderDevice},
};
use distill_gpu::shaders::ShaderError;

/// How many frames are drawn between needing something and making it.
const FRAMES_BEFORE: u32 = 2;

/// Something that takes long to make, so it is only made once it is needed, and [`FRAMES_BEFORE`]
/// later.
pub(crate) struct Later<T> {
    /// The frame in which it was first asked for.
    asked: OnceLock<u32>,
    made: OnceLock<T>,
}

impl<T> Default for Later<T> {
    fn default() -> Self {
        Self {
            asked: OnceLock::new(),
            made: OnceLock::new(),
        }
    }
}

impl<T> Later<T> {
    /// What was made, if it has been.
    pub(crate) fn get(&self) -> Option<&T> {
        self.made.get()
    }

    /// What `make` makes. Returns `None` until [`FRAMES_BEFORE`] have been drawn since the first
    /// call, so call this in each frame until it answers. `frame` is the number of this one.
    pub(crate) fn get_or_make(&self, frame: u32, make: impl FnOnce() -> T) -> Option<&T> {
        // Several jobs, or several steps, can ask in the same frame.
        let waited = frame.wrapping_sub(*self.asked.get_or_init(|| frame));
        (waited >= FRAMES_BEFORE).then(|| self.made.get_or_init(make))
    }
}

/// What is needed to compile something in a frame.
#[derive(Clone, Copy)]
pub(crate) struct Compiler<'a> {
    pub(crate) device: &'a RenderDevice,
    /// The number of the frame.
    pub(crate) frame: u32,
}

/// A part of distill's work on the GPU, with the shaders that it needs.
pub(crate) trait Compile: Sized + Send + Sync + 'static {
    fn compile(device: &RenderDevice) -> Result<Self, ShaderError>;
}

/// The app's one `T`. The render world compiles it when a job first needs it, and the main world
/// can see whether that has happened.
#[derive(Resource)]
pub(crate) struct OnDemand<T: Compile>(Arc<Later<T>>);

impl<T: Compile> OnDemand<T> {
    /// Adds it to both worlds.
    pub(crate) fn add_to(app: &mut App) {
        let shared = Arc::default();
        app.insert_resource(Self(Arc::clone(&shared)));
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.insert_resource(Self(shared));
        }
    }

    /// What was compiled, if it has been.
    pub(crate) fn get(&self) -> Option<&T> {
        self.0.get()
    }

    /// What was compiled. Returns `None` in the first frames that ask for it: see
    /// [`Later::get_or_make`].
    ///
    /// # Panics
    ///
    /// If one of distill's own shaders has a mistake, which the tests of `distill_gpu` would find.
    pub(crate) fn get_or_compile(&self, compiler: Compiler) -> Option<&T> {
        let make = || compiled(T::compile(compiler.device));
        self.0.get_or_make(compiler.frame, make)
    }
}

/// What was compiled from distill's own shaders.
///
/// # Panics
///
/// See [`OnDemand::get_or_compile`].
pub(crate) fn compiled<T>(result: Result<T, ShaderError>) -> T {
    result.unwrap_or_else(|error| panic!("one of distill's own shaders has a mistake: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The app needs the frames between asking and making to say what it waits for.
    #[test]
    fn it_is_made_a_few_frames_after_it_is_first_asked_for() {
        let later = Later::default();
        // The number of the frame starts again after the highest one.
        let first = u32::MAX;
        for frame in 0..FRAMES_BEFORE {
            // Asking more often in a frame makes no difference.
            for _ in 0..5 {
                let frame = first.wrapping_add(frame);
                assert_eq!(later.get_or_make(frame, || 1), None);
            }
            assert_eq!(later.get(), None);
        }
        let frame = first.wrapping_add(FRAMES_BEFORE);
        assert_eq!(later.get_or_make(frame, || 2), Some(&2));
        assert_eq!(later.get_or_make(frame, || 3), Some(&2));
        assert_eq!(later.get(), Some(&2));
    }
}
