//! Compiles shaders without holding up what the app draws.
//!
//! Compiling can take seconds, and the app should keep drawing in the meantime. On a desktop, it is
//! enough to do it on another thread. Everything that compiles shaders is therefore an `async fn`,
//! which the app can run wherever it likes. In a browser there is only one thread, and what the
//! browser is asked for at once holds up the frames that are drawn after it. It is therefore asked
//! to compile in the background.

#[cfg(target_arch = "wasm32")]
mod browser;

use distill_script::shaders::{Compiled, ShaderError};

use crate::wgpu_helpers::{pipeline, shader};

/// Why a user's script could not be built for the GPU. The script was checked before, so this is a bug
/// in distill or in the driver.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ScriptBuildError {
    /// One of the shaders that run the script could not be compiled.
    #[error(transparent)]
    Shader(#[from] ShaderError),
    /// wgpu or the driver does not take the script, and this is what it said.
    #[error("the GPU refused the script: {0}")]
    Refused(String),
}

/// Builds a pipeline for each of `entry_points` of `compiled`, which was made from a user's
/// scripts. `constants` are built in.
///
/// The scripts have been checked, so wgpu should have nothing left to refuse. If it does refuse
/// something, this returns the error, so that a broken pipeline is not left to fail when it runs.
pub(crate) async fn checked_pipelines<const N: usize>(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    compiled: Compiled,
    entry_points: [&str; N],
    constants: &[(&str, f64)],
) -> Result<[wgpu::ComputePipeline; N], ScriptBuildError> {
    let checked = || device.push_error_scope(wgpu::ErrorFilter::Validation);
    let scope = checked();
    let shader = shader(device, label, compiled);
    let bad_shader = scope.pop();
    let (pipelines, bad_pipeline) = compile(device, || {
        let scope = checked();
        let pipelines = entry_points
            .map(|entry_point| pipeline(device, layout, &shader, entry_point, constants));
        (pipelines, scope.pop())
    })
    .await;
    match bad_shader.await.or(bad_pipeline.await) {
        Some(error) => Err(ScriptBuildError::Refused(error.to_string())),
        None => Ok(pipelines),
    }
}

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
