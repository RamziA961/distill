//! Gives each voxelized mesh its SDF, and runs its script in the render world from the
//! voxelized mesh into that SDF. Without a script the voxelized mesh is copied over.
//! A step runs again only when what it would compute changes: a new version of its script
//! compiles, its values change, or its script is added or removed. The mesh is not
//! voxelized again.

use std::sync::{Arc, Mutex, mpsc};

use bevy::{
    platform::collections::HashMap,
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        render_asset::RenderAssets,
        render_resource::{CommandEncoder, CommandEncoderDescriptor, Texture, TextureUsages},
        renderer::{RenderDevice, RenderQueue},
        texture::GpuImage,
    },
};
use distill_core::SdfGrid;
use distill_gpu::{Script, ScriptError, ScriptStep};

use crate::{
    VoxelizationSystems, VoxelizedSdf,
    script::{SdfScript, assets::compile_scripts},
    sdf::{SdfData, sdf_image},
};

use super::{ScriptSource, Scripts};

/// How an entity's script step went.
#[derive(Component, Debug, Default)]
pub struct ScriptStatus {
    /// The step last asked for.
    requested: Option<StepKey>,
    /// Why the latest step could not run, if it could not.
    error: Option<ScriptError>,
}

impl ScriptStatus {
    /// Why the entity's script could not run with its values, if it could not. The SDF
    /// keeps the last result, or is the voxelized mesh if there was none. Compile errors are
    /// in [`crate::Scripts`].
    pub fn error(&self) -> Option<&ScriptError> {
        self.error.as_ref()
    }
}

/// What a step computes, compared to decide whether it must run again.
#[derive(Clone, Debug, PartialEq)]
enum StepKey {
    Copy,
    Script {
        script: AssetId<ScriptSource>,
        revision: u64,
        /// Values by bit pattern, so a NaN compares equal to itself and does not rerun.
        values: Vec<(String, u64)>,
    },
}

#[derive(Clone)]
enum StepOp {
    Copy,
    Script {
        script: Arc<Script>,
        values: Vec<(String, f64)>,
        /// Copy the voxelized mesh if the script cannot run, so an SDF that has never had
        /// a result shows the mesh rather than nothing.
        copy_on_error: bool,
    },
}

/// A step the main world wants run, until the render world reports back.
#[derive(Component, Clone)]
struct PendingStep {
    key: StepKey,
    op: StepOp,
}

/// Sent from the render world once a step has been submitted, or refused.
struct StepDone {
    entity: Entity,
    key: StepKey,
    /// The SDF's texture, if the step wrote it.
    texture: Option<Texture>,
    /// Why the script could not run, if it could not.
    error: Option<ScriptError>,
}

#[derive(Resource)]
struct StepDoneReceiver(Mutex<mpsc::Receiver<StepDone>>);

#[derive(Resource)]
struct StepDoneSender(mpsc::Sender<StepDone>);

struct StepJob {
    step: PendingStep,
    grid: SdfGrid,
    source: AssetId<Image>,
    target: AssetId<Image>,
}

/// Render-world work queue, keyed by the main-world entity.
#[derive(Resource, Default)]
struct StepJobs {
    /// Extracted and waiting for their images to reach the GPU.
    pending: HashMap<Entity, StepJob>,
    /// Submitted, until the main world hears about it; kept so they are not run again.
    submitted: HashMap<Entity, StepKey>,
}

pub(super) struct ScriptStepsPlugin;

impl Plugin for ScriptStepsPlugin {
    fn build(&self, app: &mut App) {
        let (sender, receiver) = mpsc::channel();
        app.insert_resource(StepDoneReceiver(Mutex::new(receiver)))
            .add_systems(
                Update,
                (compile_scripts, add_sdf, queue_steps, receive_steps)
                    .chain()
                    // In the same frame as a mesh is voxelized.
                    .after(VoxelizationSystems),
            );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .insert_resource(StepDoneSender(sender))
            .init_resource::<StepJobs>()
            .add_systems(ExtractSchedule, extract_steps)
            .add_systems(
                Render,
                run_steps
                    .after(RenderSystems::PrepareAssets)
                    .before(RenderSystems::Render),
            );
    }
}

/// The step an entity should have now, or `None` while its script is still loading.
fn wanted_step(
    script: Option<&SdfScript>,
    scripts: &Scripts,
    sources: &Assets<ScriptSource>,
    asset_server: &AssetServer,
) -> Option<(StepKey, StepOp)> {
    let Some(script) = script else {
        return Some((StepKey::Copy, StepOp::Copy));
    };
    let id = script.script.id();
    match scripts.get(id).and_then(|compiled| compiled.latest()) {
        Some((revision, compiled)) => Some((
            StepKey::Script {
                script: id,
                revision,
                values: script
                    .values
                    .iter()
                    .map(|(name, value)| (name.clone(), value.to_bits()))
                    .collect(),
            },
            StepOp::Script {
                script: compiled.clone(),
                values: script.values.clone(),
                copy_on_error: false,
            },
        )),
        // No version has compiled. Wait while one may soon: the script is loading, or has
        // loaded and compiles this frame. Otherwise show the voxelized mesh: it failed to
        // compile or to load, or it was removed.
        None if scripts.get(id).is_none()
            && (sources.contains(id) || asset_server.load_state(id).is_loading()) =>
        {
            None
        }
        None => Some((StepKey::Copy, StepOp::Copy)),
    }
}

/// Gives each voxelized mesh an empty SDF for its steps to write.
fn add_sdf(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    voxelized: Query<(Entity, &VoxelizedSdf), Without<SdfData>>,
) {
    for (entity, voxelized) in voxelized.iter() {
        let grid = voxelized.grid;
        commands.entity(entity).insert((
            SdfData {
                grid,
                // A step copies into it when there is no script.
                sdf: images.add(sdf_image(&grid, TextureUsages::COPY_DST)),
                texture: None,
            },
            ScriptStatus::default(),
        ));
    }
}

fn queue_steps(
    mut commands: Commands,
    scripts: Res<Scripts>,
    sources: Res<Assets<ScriptSource>>,
    asset_server: Res<AssetServer>,
    mut query: Query<(
        Entity,
        &VoxelizedSdf,
        &SdfData,
        &mut ScriptStatus,
        Option<&SdfScript>,
    )>,
) {
    for (entity, voxelized, sdf, mut status, script) in query.iter_mut() {
        if !voxelized.is_voxelized() {
            continue;
        }
        let Some((key, mut op)) = wanted_step(script, &scripts, &sources, &asset_server) else {
            continue;
        };
        if status.requested.as_ref() == Some(&key) {
            continue;
        }
        if let StepOp::Script { copy_on_error, .. } = &mut op {
            *copy_on_error = !sdf.is_computed();
        }
        status.requested = Some(key.clone());
        commands.entity(entity).insert(PendingStep { key, op });
    }
}

fn extract_steps(
    mut jobs: ResMut<StepJobs>,
    steps: Extract<Query<(Entity, &PendingStep, &VoxelizedSdf, &SdfData)>>,
) {
    let StepJobs { pending, submitted } = &mut *jobs;
    // Forget entities that were despawned or whose step is done.
    pending.retain(|&entity, job| {
        steps
            .get(entity)
            .is_ok_and(|(_, s, ..)| s.key == job.step.key)
    });
    submitted.retain(|&entity, key| steps.get(entity).is_ok_and(|(_, s, ..)| s.key == *key));
    for (entity, step, voxelized, sdf) in steps.iter() {
        if pending.contains_key(&entity) || submitted.contains_key(&entity) {
            continue;
        }
        pending.insert(
            entity,
            StepJob {
                step: step.clone(),
                grid: sdf.grid,
                source: voxelized.image.id(),
                target: sdf.sdf.id(),
            },
        );
    }
}

/// Records every step whose images are on the GPU into one encoder, before this frame
/// draws, so the preview shows the result in the same frame.
fn run_steps(
    mut jobs: ResMut<StepJobs>,
    images: Res<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    sender: Res<StepDoneSender>,
) {
    let StepJobs { pending, submitted } = &mut *jobs;
    let mut encoder = None;
    let mut done = Vec::new();
    pending.retain(|&entity, job| {
        let (Some(source), Some(target)) = (images.get(job.source), images.get(job.target)) else {
            return true;
        };
        let encoder = encoder.get_or_insert_with(|| {
            device.create_command_encoder(&CommandEncoderDescriptor {
                label: Some("distill script steps"),
            })
        });
        let copy = |encoder: &mut CommandEncoder| {
            encoder.copy_texture_to_texture(
                source.texture.as_image_copy(),
                target.texture.as_image_copy(),
                source.texture.size(),
            );
        };
        let (wrote, error) = match &job.step.op {
            StepOp::Copy => {
                copy(encoder);
                (true, None)
            }
            StepOp::Script {
                script,
                values,
                copy_on_error,
            } => {
                let values: Vec<_> = values.iter().map(|(n, v)| (n.as_str(), *v)).collect();
                match ScriptStep::new(device.wgpu_device(), script, &values) {
                    Ok(step) => {
                        step.run(
                            device.wgpu_device(),
                            encoder,
                            &job.grid,
                            &source.texture_view,
                            &target.texture_view,
                        );
                        (true, None)
                    }
                    Err(error) => {
                        if *copy_on_error {
                            copy(encoder);
                        }
                        (*copy_on_error, Some(error))
                    }
                }
            }
        };
        done.push(StepDone {
            entity,
            key: job.step.key.clone(),
            texture: wrote.then(|| target.texture.clone()),
            error,
        });
        false
    });

    if let Some(encoder) = encoder {
        queue.submit([encoder.finish()]);
    }
    for step in done {
        submitted.insert(step.entity, step.key.clone());
        // The receiver lives as long as the app.
        _ = sender.0.send(step);
    }
}

fn receive_steps(
    mut commands: Commands,
    receiver: Res<StepDoneReceiver>,
    mut query: Query<(&mut SdfData, &mut ScriptStatus, Option<&PendingStep>)>,
) {
    let receiver = receiver.0.lock().unwrap_or_else(|e| e.into_inner());
    for StepDone {
        entity,
        key,
        texture,
        error,
    } in receiver.try_iter()
    {
        // The entity may have been despawned meanwhile.
        let Ok((mut sdf, mut status, pending)) = query.get_mut(entity) else {
            continue;
        };
        if let Some(texture) = texture {
            sdf.texture = Some(texture);
        }
        if let Some(error) = &error {
            // The SDF keeps the last result, or shows the voxelized mesh if it had none.
            error!("Cannot run the script on entity {entity:?}:\n{error}");
        }
        status.error = error;
        if pending.is_some_and(|p| p.key == key) {
            commands.entity(entity).remove::<PendingStep>();
        }
    }
}
