//! The exports that agents ask for. They go on in the background, so that the window does not
//! freeze under the user, and agents ask how far one has got.

use std::ops::ControlFlow;

use bevy::{prelude::*, render::renderer::RenderDevice};
use distill_bevy::SdfPipeline;

use super::{
    ExportRequest, Exported,
    background::{Background, Finished},
};
use crate::{
    error::UserError,
    files::{Marks, Writer},
    object::{Actor, settled},
};

/// Carries on with the exports that agents have started.
pub struct AgentExportsPlugin;

impl Plugin for AgentExportsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AgentExports>()
            .add_systems(Update, advance.run_if(resource_exists::<RenderDevice>))
            .add_systems(Last, finish_writing.run_if(on_message::<AppExit>));
    }
}

/// The exports that agents have started in this window. Each has a number, counted from 0.
#[derive(Resource, Default)]
pub struct AgentExports {
    /// How the finished ones ended, by number. These are kept, as an agent may ask late.
    finished: Vec<Result<Exported, UserError>>,
    /// The one that is under way, which has the next number.
    under_way: Option<Background<Finished>>,
    /// The files they have written. Agents can export to them again without asking, as long as
    /// nobody has changed them.
    files: Marks,
}

/// A browser has no control server, so nobody asks there.
#[cfg(not(target_family = "wasm"))]
impl AgentExports {
    /// How export `number` ended, or `None` while it is under way. Fails if it was never started.
    pub fn result(&self, number: usize) -> Result<Option<&Exported>, UserError> {
        match self.finished.get(number) {
            Some(Ok(exported)) => Ok(Some(exported)),
            Some(Err(error)) => Err(error.clone()),
            None if number == self.finished.len() && self.under_way.is_some() => Ok(None),
            None => Err(UserError::new(format!(
                "No export {number} was started in this window."
            ))),
        }
    }
}

/// Starts an export for an agent, and returns its number. This fails as not ready while the steps
/// are running, as the result would not have every change yet, and while another export is under
/// way.
pub fn start_for_agent(
    world: &mut World,
    request: ExportRequest,
    overwrite: bool,
) -> Result<usize, UserError> {
    let has_steps = world.query::<&SdfPipeline>().iter(world).next().is_some();
    if has_steps && !settled(world) {
        return Err(UserError::not_ready("The steps are still running."));
    }
    let exports = world.resource::<AgentExports>();
    if exports.under_way.is_some() {
        return Err(UserError::not_ready("Another export is still under way."));
    }
    let number = exports.finished.len();
    let writer = Writer::of(Actor::Agent, overwrite, exports.files.clone());
    let started = Background::export(world, request, writer)?;
    world.resource_mut::<AgentExports>().under_way = Some(started);
    Ok(number)
}

/// Continues the export that is under way as far as possible in this frame.
fn advance(mut exports: ResMut<AgentExports>, device: Res<RenderDevice>) {
    let Some(export) = exports.under_way.take() else {
        return;
    };
    match export.advance(&device) {
        ControlFlow::Continue(export) => exports.under_way = Some(export),
        ControlFlow::Break((result, writer)) => {
            exports.files.extend(writer.written());
            exports.finished.push(result);
        }
    }
}

/// Lets files that are being written finish before the app closes. The app still answers once after
/// this, so the agent can hear how it ended.
fn finish_writing(mut exports: ResMut<AgentExports>) {
    if let Some(export) = exports.under_way.take() {
        exports.finished.push(export.finish_writing());
    }
}
