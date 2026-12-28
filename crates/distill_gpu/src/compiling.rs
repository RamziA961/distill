//! Compiles shaders without holding up what the app draws.
//!
//! Compiling can take seconds, and the app should keep drawing in the meantime. On a desktop, it is
//! enough to do it on another thread. Everything that compiles shaders is therefore an `async fn`,
//! which the app can run wherever it likes. In a browser there is only one thread, and what the
//! browser is asked for at once holds up the frames that are drawn after it. It is therefore asked
//! to compile in the background.

#[cfg(target_arch = "wasm32")]
mod browser;

/// What `make` makes, which may only be pipelines and what belongs to them. All other objects have
/// to be made before, because `make` can be called more than once.
///
/// On a desktop, this does all the work before it returns control. In a browser, it waits until the
/// browser has compiled the pipelines in the background.
pub(crate) async fn compile<T>(device: &wgpu::Device, make: impl Fn() -> T) -> T {
    #[cfg(target_arch = "wasm32")]
    return browser::compile(device, make).await;
    #[cfg(not(target_arch = "wasm32"))]
    {
        _ = device;
        make()
    }
}
