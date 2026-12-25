//! Runs each entity's pipeline in the render world, from its voxelized mesh to its SDF.
//!
//! Every run computes every step from the voxelized mesh: steps are cheap beside
//! voxelizing, and a run that starts from nothing it did not make cannot be thrown off by
//! another, dropped or still on its way. A run keeps only the result, and the output the
//! preview shows when that is another step's: its steps write the result and one scratch
//! field in turn, so it writes two or three fields however many steps it has. A long run is
//! spread over frames, so it writes fields nothing shows, which take the shown ones' place
//! once it is done and is known to have had room for all it wrote; a change made meanwhile
//! runs after it. Other steps' outputs are computed again when read ([`crate::SdfData::read_back_at`]). A step
//! switched off passes its input through without a pass of its own. The mesh is voxelized
//! again only when its grid changes, as the room its steps need does.
//!
//! Fields are sparse, held in the render world's [`crate::SparseFields`] and named in the
//! main world by a [`crate::FieldHandle`] each. Each step's output has a pool of bricks
//! the main world sizes, at first from the voxelized mesh's: a run whose steps need more is
//! run again with room for them, once their counts come back, and a mesh whose steps need
//! more than the brick budget is voxelized coarser. Each field holds its values in bricks
//! as far from its surface as the step after it is measured to read, as its entity's
//! `StepReads` keep it, the voxelized mesh too, through its [`MeshBand`]; so a step reads
//! exact values in one run, or, should it read further than measured, the next. After
//! each run, a check of the result's faces says whether the result reaches the grid's
//! edge.

use std::sync::Arc;

use bevy::prelude::*;

use super::{
    SdfPipeline,
    bands::{bands, reads_of, size_mesh_bands},
    counts::{Counting, Unshown, read_counts},
    fields::{Shown, shown},
    job::{PendingRun, Run, RunJobPlugin, StepsUnavailable},
    outputs::{
        Asked, StepOutputs, forget_old_grid, read_steepness, release_fields, update_preview,
    },
    reads::StepReads,
    settled::{SettledSteps, keep_settled},
    status::{PipelineStatus, StepError, explain, settle},
    wanted::{PipelineAssets, Wanted},
};
use crate::{
    GridRoom, ScriptSystems, VoxelizationSystems, VoxelizedSdf, render_jobs::JobsDone,
    sdf::SdfData, steps::StepPrograms, voxelization::BrickLimit,
};

pub(super) struct RunPlugin;

impl Plugin for RunPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(RunJobPlugin);
        app.add_systems(
            Update,
            size_mesh_bands
                .after(ScriptSystems)
                // So the mesh's band follows how far a rough look finds its steps read.
                .after(super::room::read_rough_looks)
                // Known steps read as far as they did when they settled.
                .after(super::room::size_rooms)
                // So a mesh is voxelized as deep as its first step reads.
                .before(VoxelizationSystems),
        );
        app.add_systems(
            Update,
            (
                forget_old_grid,
                add_sdf,
                queue_runs,
                receive_runs,
                read_steepness,
                read_counts,
                keep_settled,
                update_preview,
                release_fields,
            )
                .chain()
                .after(ScriptSystems)
                // In the same frame as a mesh is voxelized.
                .after(VoxelizationSystems),
        );
    }
}

/// Gives each voxelized mesh an SDF, at first the voxelized mesh itself.
fn add_sdf(mut commands: Commands, voxelized: Query<(Entity, &VoxelizedSdf), Without<SdfData>>) {
    for (entity, voxelized) in voxelized.iter() {
        commands.entity(entity).insert((
            SdfData {
                grid: voxelized.grid,
                sdf: voxelized.field.clone(),
                preview: voxelized.field.clone(),
                steepness: 1.0,
                preview_steepness: 1.0,
                replay: None,
                fields: default(),
                recipe: Arc::new([]),
                kept: Vec::new(),
            },
            PipelineStatus::default(),
            StepOutputs::default(),
        ));
    }
}

/// What `queue_runs` reads and writes of each entity.
type RunState<'a> = (
    Entity,
    &'a VoxelizedSdf,
    &'a mut PipelineStatus,
    &'a mut StepOutputs,
    Option<&'a PendingRun>,
    Option<&'a GridRoom>,
    Option<&'a SettledSteps>,
    Option<(&'a SdfPipeline, &'a mut StepPrograms, &'a mut StepReads)>,
);

/// Asks for a run of each entity's steps whenever what they compute, how far their outputs
/// hold values or the step previewed changes, and says whether they have settled.
fn queue_runs(
    mut commands: Commands,
    assets: PipelineAssets,
    limit: BrickLimit,
    unavailable: Option<Res<StepsUnavailable>>,
    mut query: Query<RunState>,
) {
    for (entity, voxelized, mut status, mut outputs, pending, room, settled, pipeline) in
        query.iter_mut()
    {
        if !voxelized.is_voxelized() {
            settle(&mut status, false);
            continue;
        }
        outputs.start_on(voxelized.grid);

        // Without a pipeline, the result is the voxelized mesh.
        let (pipeline, wanted, reads) = match pipeline {
            None => (None, Wanted::default(), Vec::new()),
            Some((pipeline, mut programs, mut reads)) => {
                let Some(wanted) = assets.wanted(pipeline, &mut programs) else {
                    settle(&mut status, false);
                    continue;
                };
                let reads = reads_of(&mut reads, &wanted);
                (Some(pipeline), wanted, reads)
            }
        };
        let wanted = match unavailable {
            Some(_) => wanted.refused(&StepError::Unavailable),
            None => wanted,
        };
        let running = wanted.running();
        let preview = match shown(&running, pipeline.and_then(|pipeline| pipeline.preview)) {
            Shown::Step(step) => Some(step),
            // Shown without a field of its own.
            Shown::Result | Shown::Mesh => None,
        };
        outputs.running = running;
        // Bands change as the steps are found to read further, and the steps run again.
        let (bands, _) = bands(&wanted.steps, &reads);
        let asked = Asked {
            keys: wanted.keys(),
            bands: (bands.into_iter())
                .map(|band| band.on(&voxelized.grid))
                .collect(),
            preview,
        };

        if outputs
            .asked
            .as_ref()
            .is_some_and(|last| last.covers(&asked))
        {
            let compiled = pipeline.is_none_or(|pipeline| assets.scripts_compiled(pipeline));
            let room_settled = room.is_none_or(GridRoom::is_settled);
            // A run's brick counts may yet ask for it again with room for more.
            let done = pending.is_none() && outputs.is_read_back();
            explain(&mut status, wanted);
            settle(&mut status, compiled && room_settled && done);
            continue;
        }
        settle(&mut status, false);
        // One run at a time, each of what is asked for as it starts: were a run dropped for
        // each change, a value dragged would show nothing until it was let go.
        if pending.is_some() {
            continue;
        }

        debug!(
            bands = ?asked.bands,
            ?reads,
            "Running entity {entity:?}'s steps, each output held as far as the step after it reads."
        );
        // Known steps start with room for the bricks they took.
        if let Some(known) = settled.and_then(|settled| settled.get(wanted.fingerprint())) {
            let capacity = known.capacity.max(voxelized.first_capacity());
            outputs.capacity = outputs.capacity.max(Some(capacity));
        }
        let check_faces = room.is_some();
        commands.entity(entity).insert(PendingRun::new(
            &wanted,
            &asked,
            voxelized,
            &mut outputs,
            limit.most(),
            check_faces,
        ));
        outputs.asked = Some(asked);
        status.start(wanted);
    }
}

/// What `receive_runs` reads and writes of each entity.
type Received<'a> = (
    &'a mut PipelineStatus,
    &'a mut StepOutputs,
    Option<&'a PendingRun>,
);

/// Starts reading back what each run just submitted found, which says whether to show it.
fn receive_runs(mut commands: Commands, done: Res<JobsDone<Run>>, mut query: Query<Received>) {
    for (entity, done) in done.take() {
        // The entity may have been despawned meanwhile.
        let Ok((mut status, mut outputs, pending)) = query.get_mut(entity) else {
            continue;
        };
        // Only the run asked for last says what the SDF now is; an earlier one that
        // finished first is followed by it.
        let Some(run) = pending.filter(|run| run.generation == done.generation) else {
            continue;
        };
        if let Some(faces) = &done.faces {
            faces.start();
        }
        match done.steepness {
            Some((probe, fields)) => {
                probe.start();
                outputs.measuring.push((run.generation, probe, fields));
            }
            // Nothing measures them: trusted as distances, as the measure's absence says.
            None => {
                let ones = vec![1.0; run.measure.len()];
                outputs.measured(run.generation, &run.measure, Some(ones));
            }
        }
        for (step, error) in done.errors {
            error!("Cannot run step {step} of the pipeline on entity {entity:?}:\n{error}");
            status.refuse(step, error);
        }
        // Done with, whether or not the run is shown.
        outputs.released.extend(run.scratch.clone());
        done.count.start();
        outputs.counting.push_back(Counting {
            run: Unshown {
                run: run.clone(),
                kept: done.kept,
                replay: done.replay,
                fields: done.fields,
            },
            counts: done.count,
            faces: done.faces,
        });
        commands.entity(entity).remove::<PendingRun>();
    }
}
