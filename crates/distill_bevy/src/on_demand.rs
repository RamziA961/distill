//! Shaders that are only compiled once something needs them.
//!
//! Compiling shaders takes a browser seconds on some computers, and nothing is drawn in the
//! meantime. The app opens with an empty scene, which needs none of the shaders that make models.
//! So they are not compiled when the app starts, but the first time that a job uses them.

use std::sync::OnceLock;

use bevy::{prelude::*, render::renderer::RenderDevice};
use distill_gpu::shaders::ShaderError;

/// A part of distill's work on the GPU, with the shaders that it needs.
pub(crate) trait Compile: Sized + Send + Sync + 'static {
    fn compile(device: &RenderDevice) -> Result<Self, ShaderError>;
}

/// The render world's `T`, which is compiled when it is first asked for.
#[derive(Resource)]
pub(crate) struct OnDemand<T: Compile>(OnceLock<T>);

impl<T: Compile> Default for OnDemand<T> {
    fn default() -> Self {
        Self(OnceLock::new())
    }
}

impl<T: Compile> OnDemand<T> {
    /// # Panics
    ///
    /// If one of distill's own shaders has a mistake, which the tests of `distill_gpu` would find.
    pub(crate) fn get(&self, device: &RenderDevice) -> &T {
        self.0.get_or_init(|| compiled(T::compile(device)))
    }
}

/// What was compiled from distill's own shaders.
///
/// # Panics
///
/// See [`OnDemand::get`].
pub(crate) fn compiled<T>(result: Result<T, ShaderError>) -> T {
    result.unwrap_or_else(|error| panic!("one of distill's own shaders has a mistake: {error}"))
}
