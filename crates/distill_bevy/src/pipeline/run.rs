//! Runs each entity's pipeline in the render world, from its voxelized mesh to its SDF.
//!
//! **What a run computes.** Every run computes every step again, starting from the voxelized
//! mesh. Steps are cheap compared to voxelizing, and a run that only uses what it made itself
//! cannot be disturbed by another run that was dropped or is still on its way. The mesh is only
//! voxelized again if its grid changes, for example because its steps need more room. A step
//! that is switched off passes its input through and has no pass of its own.
//!
//! **What a run keeps.** It keeps the result and, if the preview shows another step's output,
//! that output too. The steps write the result and one scratch field in turn, so a run writes
//! two or three fields, however many steps it has. The outputs of other steps are computed again
//! when they are read ([`crate::SdfData::read_back_at`]).
//!
//! **When a run is shown.** A long run is spread over several frames, so it writes fields that
//! nothing shows. These replace the shown ones once the run is done and is known to have had
//! enough room for everything it wrote. If something changes in the meantime, another run
//! follows.
//!
//! **When a step is broken.** The steps as they last all worked run instead, so that the model is
//! never a mix of old and new ones. A run in which the GPU refuses a step is not shown.
//!
//! **How large its fields are.** Fields are sparse. The render world holds them in
//! [`crate::SparseFields`], and the main world refers to each by a [`crate::sdf::FieldHandle`]. The
//! main world decides how many bricks the pool of each step's output has, starting from the size
//! of the voxelized mesh's pool. Once the brick counts of a run are back, it is repeated with
//! more room if its steps need that. If they need more than the brick budget, the mesh is
//! voxelized coarser.
//!
//! **How deep its fields are.** Each field holds its values in bricks as far from its surface as
//! the next step was measured to read. The entity's `StepReads` keep these measurements. The
//! voxelized mesh does the same, through its [`MeshBand`]. A step then reads exact values in a
//! single run. If it reads further than was measured, the next run has them.
//!
//! After each run, the faces of the result are checked, to see whether it reaches the grid's
//! edge.

use std::sync::Arc;

use bevy::prelude::*;

use super::{
    SdfPipeline,
    bands::{bands, reads_of},
    counts::{Counting, Unshown, read_counts},
    fields::{Shown, shown},
    fitting::Fitting,
    forecast::with_slack,
    job::{PendingRun, Run, RunJobPlugin},
    outputs::{
        Asked, StepOutputs, forget_old_grid, read_steepness, release_fields, update_preview,
    },
    reads::StepReads,
    status::{PipelineStatus, explain, settle},
    wanted::{LastWorking, PipelineAssets, Wanted},
};
use crate::{
    GridRoom, VoxelizedSdf,
    gpu::jobs::JobsDone,
    script::ScriptSystems,
    sdf::{FieldAt, SdfData},
    steps::StepPrograms,
    voxelization::{BrickLimit, VoxelizationSystems},
};

pub(super) struct RunPlugin;

impl Plugin for RunPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(RunJobPlugin);
        app.add_systems(
            Update,
            (
                forget_old_grid,
                add_sdf,
                queue_runs,
                receive_runs,
                read_steepness,
                read_counts,
                update_preview,
                release_fields,
            )
                .chain()
                .after(ScriptSystems)
                // Run in the same frame in which a mesh is voxelized.
                .after(VoxelizationSystems),
        );
    }
}

/// Gives each voxelized mesh an SDF, which is the voxelized mesh itself at first.
fn add_sdf(mut commands: Commands, voxelized: Query<(Entity, &VoxelizedSdf), Without<SdfData>>) {
    for (entity, voxelized) in voxelized.iter() {
        commands.entity(entity).insert((
            SdfData {
                grid: voxelized.grid,
                sdf: voxelized.field.clone(),
                preview: voxelized.field.clone(),
                previewed: FieldAt::Result,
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

/// The components that `queue_runs` reads and writes.
type RunState<'a> = (
    Entity,
    &'a VoxelizedSdf,
    &'a mut PipelineStatus,
    &'a mut StepOutputs,
    Option<&'a PendingRun>,
    Option<&'a GridRoom>,
    Option<&'a Fitting>,
    Option<(
        &'a SdfPipeline,
        &'a mut StepPrograms,
        &'a mut LastWorking,
        &'a mut StepReads,
    )>,
);

/// Asks for a run of an entity's steps whenever one of these changes: what the steps compute,
/// how far their outputs hold values, or which step is previewed. Also says whether the steps
/// have settled.
fn queue_runs(
    mut commands: Commands,
    assets: PipelineAssets,
    limit: BrickLimit,
    mut query: Query<RunState>,
) {
    for (entity, voxelized, mut status, mut outputs, pending, room, fitting, pipeline) in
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
            Some((pipeline, mut programs, mut last, mut reads)) => {
                let Some(wanted) = assets.wanted(pipeline, &mut programs, &mut last) else {
                    settle(&mut status, false);
                    continue;
                };
                let reads = reads_of(&mut reads, &wanted);
                (Some(pipeline), wanted, reads)
            }
        };
        let running = wanted.running();
        explain(&mut status, wanted.problems.clone());
        outputs.previewing = wanted.preview;
        let preview = match shown(&running, wanted.preview) {
            Shown::Step(step) => Some(step),
            // This is shown without a field of its own.
            Shown::Result | Shown::Mesh => None,
        };
        outputs.running = running;
        // If the steps are found to read further, the bands change and the steps run again.
        let (bands, _) = bands(&wanted.steps, &reads);
        let asked = Asked {
            keys: wanted.keys(),
            bands: (bands.into_iter())
                .map(|band| band.on(&voxelized.grid))
                .collect(),
            preview,
        };

        if outputs.covers(&asked, limit.most()) {
            let compiled = pipeline.is_none_or(|pipeline| assets.scripts_compiled(pipeline));
            let fitted = room.is_none_or(GridRoom::is_settled)
                && fitting.is_none_or(|fitting| fitting.is_fitted_to(wanted.fingerprint()));
            // Wait for the brick counts, because they may show that the run has to be repeated
            // with more room.
            let done = pending.is_none() && outputs.is_read_back();
            settle(&mut status, compiled && fitted && done);
            continue;
        }
        settle(&mut status, false);
        // Only one run goes at a time, and each does what is asked for when it starts. If every
        // change dropped the current run, a value being dragged would show nothing until it was
        // let go.
        if pending.is_some() {
            continue;
        }

        debug!(
            bands = ?asked.bands,
            ?reads,
            "Running entity {entity:?}'s steps, each output held as far as the step after it reads."
        );
        let expected = fitting
            .and_then(|fitting| fitting.expected(wanted.fingerprint()))
            .map(with_slack);
        let check_faces = room.is_some();
        commands.entity(entity).insert(PendingRun::new(
            &wanted,
            &asked,
            voxelized,
            &mut outputs,
            expected,
            limit.most(),
            check_faces,
        ));
        outputs.asked = Some(asked);
        outputs.past_limit = None;
        status.start();
    }
}

/// The components that `receive_runs` reads and writes.
type Received<'a> = (&'a mut StepOutputs, Option<&'a PendingRun>);

/// Starts reading back what each newly submitted run found, which decides whether it is shown.
fn receive_runs(mut commands: Commands, done: Res<JobsDone<Run>>, mut query: Query<Received>) {
    for (entity, generation, done) in done.take() {
        // The entity may have been despawned in the meantime.
        let Ok((mut outputs, pending)) = query.get_mut(entity) else {
            continue;
        };
        // Only the last run that was asked for says what the SDF is now. If an earlier one
        // finishes first, this one still follows.
        let Some(run) = pending.filter(|run| run.generation == generation) else {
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
            // Nothing measures these fields. Without a measurement, they are treated as
            // distances.
            None => {
                let ones = vec![1.0; run.measure.len()];
                outputs.measured(run.generation, &run.measure, Some(ones));
            }
        }
        for (step, error) in &done.errors {
            error!("Cannot run step {step} of the pipeline on entity {entity:?}:\n{error}");
        }
        // The scratch field is no longer needed, whether or not the run is shown.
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
            refused: !done.errors.is_empty(),
            faces: done.faces,
        });
        commands.entity(entity).remove::<PendingRun>();
    }
}
