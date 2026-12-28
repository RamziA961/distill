//! Checks whether the GPU can do what distill needs. If it cannot, nothing is asked of it: it would
//! refuse the shaders, and Bevy would then end the app.

use bevy::{
    prelude::*,
    render::{
        RenderApp,
        renderer::{RenderAdapter, RenderDevice},
    },
};
use distill_gpu::check_sdf_format;

/// Exists if no field can be made, so that nothing would be shown for any model. Check this before
/// you spawn a model, to tell the user. It is in the main world and in the render world.
#[derive(Resource, Clone, Debug)]
pub enum FieldsUnavailable {
    /// The app does not use a GPU, as in some tests.
    NoGpu,
    /// The GPU cannot hold fields, for this reason.
    Unsupported(String),
}

pub(crate) struct GpuSupportPlugin;

impl Plugin for GpuSupportPlugin {
    fn build(&self, _: &mut App) {}

    fn finish(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            app.insert_resource(FieldsUnavailable::NoGpu);
            return;
        };
        let device = render_app.world().resource::<RenderDevice>();
        let adapter = render_app.world().resource::<RenderAdapter>();
        if let Err(error) = check_sdf_format(adapter, device.wgpu_device()) {
            error!("This GPU cannot hold fields, so no model will be shown: {error}");
            let unavailable = FieldsUnavailable::Unsupported(error.to_string());
            render_app.insert_resource(unavailable.clone());
            app.insert_resource(unavailable);
        }
    }
}
