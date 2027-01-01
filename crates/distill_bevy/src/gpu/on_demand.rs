//! Shaders that are only compiled once something needs them, in the background.
//!
//! Compiling shaders can take seconds. The app opens with an empty scene, which needs none of the
//! shaders that make models. So they are not compiled when the app starts, but the first time that a
//! job uses them. The app goes on drawing until they are ready.

use std::sync::{Arc, OnceLock};

use bevy::{
    prelude::*,
    render::{RenderApp, renderer::RenderDevice},
    tasks::{AsyncComputeTaskPool, ConditionalSendFuture, Task},
};
use distill_script::shaders::ShaderError;

/// Something that takes long to make, so it is only made once it is needed, in the background. If
/// this is dropped before it is made, the work stops as soon as it can.
pub(crate) struct Later<T> {
    made: Arc<OnceLock<T>>,
    /// What makes it, once that has been asked for.
    making: OnceLock<Task<()>>,
}

impl<T> Default for Later<T> {
    fn default() -> Self {
        Self {
            made: Arc::default(),
            making: OnceLock::new(),
        }
    }
}

impl<T: Send + Sync + 'static> Later<T> {
    /// What was made, if it is ready.
    pub(crate) fn get(&self) -> Option<&T> {
        self.made.get()
    }

    /// What `make` makes, if it is ready. The first call starts making it, so call this in each
    /// frame until it answers.
    pub(crate) fn get_or_make<F>(&self, make: impl FnOnce() -> F) -> Option<&T>
    where
        F: ConditionalSendFuture<Output = T> + 'static,
    {
        self.making.get_or_init(|| {
            let (made, make) = (self.made.clone(), make());
            AsyncComputeTaskPool::get().spawn(async move {
                // Only this task sets it.
                _ = made.set(make.await);
            })
        });
        self.get()
    }
}

/// A part of distill's work on the GPU, with the shaders that it needs.
pub(crate) trait Compile: Sized + Send + Sync + 'static {
    fn compile(
        device: RenderDevice,
    ) -> impl ConditionalSendFuture<Output = Result<Self, ShaderError>> + 'static;
}

/// The app's one `T`, compiled when a job first needs it. Add it with [`add_on_demand`].
#[derive(Resource)]
pub(crate) struct OnDemand<T: Compile>(Arc<Later<T>>);

impl<T: Compile> OnDemand<T> {
    /// What was compiled, if it is ready.
    pub(crate) fn get(&self) -> Option<&T> {
        self.0.get()
    }

    /// What was compiled, if it is ready: see [`Later::get_or_make`].
    pub(crate) fn get_or_compile(&self, device: &RenderDevice) -> Option<&T> {
        self.0.get_or_make(|| {
            let compiling = T::compile(device.clone());
            async { compiled(compiling.await) }
        })
    }
}

/// Adds an [`OnDemand<T>`](OnDemand) to the app, which is not compiled yet.
///
/// Bevy keeps its data in two separate worlds: the main world with the objects and the UI, and the
/// render world with what is needed to draw. The jobs that compile `T` run in the render world. The
/// main world tells the user what is being compiled. Both therefore get the same one.
pub(crate) fn add_on_demand<T: Compile>(app: &mut App) {
    let shared = Arc::default();
    app.insert_resource(OnDemand::<T>(Arc::clone(&shared)));
    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        render_app.insert_resource(OnDemand::<T>(shared));
    }
}

/// What was compiled from distill's own shaders.
///
/// # Panics
///
/// If one of them has a mistake, which the tests of `distill_gpu` would find.
pub(crate) fn compiled<T>(result: Result<T, ShaderError>) -> T {
    result.unwrap_or_else(|error| panic!("one of distill's own shaders has a mistake: {error}"))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use bevy::tasks::{TaskPool, futures_lite::future::pending};

    use super::*;

    /// Several jobs can ask for the same thing, and none of them may wait for it.
    #[test]
    fn it_is_made_once_and_nothing_waits_for_it() {
        AsyncComputeTaskPool::get_or_init(TaskPool::new);
        let never = Later::<i32>::default();
        assert_eq!(never.get_or_make(pending), None);

        let later = Later::default();
        assert_eq!(later.get(), None);
        let asked = Instant::now();
        while later.get_or_make(|| async { 1 }).is_none() {
            assert!(asked.elapsed() < Duration::from_secs(10), "it is not made");
            std::thread::yield_now();
        }
        assert_eq!(later.get_or_make(|| async { 2 }), Some(&1));
    }
}
