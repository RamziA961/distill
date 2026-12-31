//! Reads back from the GPU what the steps of each run asked for and found, and acts on it:
//!
//! - If the run had room for all the bricks that it asked for, it is shown.
//! - If the steps need more bricks than the pools hold, or inputs that hold more values, they
//!   run again with those.
//! - If they need more bricks than the limit allows, the mesh is voxelized coarser.

use std::{collections::HashMap, sync::Arc};

use bevy::{prelude::*, render::renderer::RenderDevice};
use distill_core::SdfGrid;
use distill_gpu::{Band, FaceProbe, SparseSdf, StepCount, StepCounts};

use super::{
    fitting::{Fitting, Ran},
    forecast::with_slack,
    job::PendingRun,
    outputs::StepOutputs,
    reads::StepReads,
    status::{PipelineStatus, set_leaked, settle},
    wanted::{StepKey, fingerprint, scripts_fingerprint},
};
use crate::{
    GridRoom, SdfData, VoxelizedSdf,
    sdf::{FieldId, Replay},
    voxelization::BrickLimit,
};

/// A run on the GPU, and what each of its steps asked for and found, on its way back.
pub(super) struct Counting {
    pub(super) run: Unshown,
    pub(super) counts: StepCounts,
    /// Whether the GPU refused one of the steps. The run then only shows what the others make, so it
    /// is not shown.
    pub(super) refused: bool,
    /// The check of the result's faces, if the entity has room that can be fitted to it. It is
    /// only used once the counts say that the run had every brick that it asked for. If bricks
    /// are missing, the result does not show how far it should reach.
    pub(super) faces: Option<FaceProbe>,
}

/// What a run wrote. It is not shown until the counts say that the run had room for every brick
/// that it asked for. Without that room, parts of the model are missing. A step that measures
/// distances again would then also make the rest reach places that it should not.
pub(super) struct Unshown {
    pub(super) run: PendingRun,
    /// The fields that the run kept, by the step whose output each holds.
    pub(super) kept: Vec<(usize, Arc<SparseSdf>)>,
    pub(super) replay: Replay,
    /// The voxelized mesh's field, and each field that the run kept.
    pub(super) fields: HashMap<FieldId, Arc<SparseSdf>>,
}

impl Unshown {
    /// The steps that ran, in order, each with the band that its output held.
    fn steps(&self) -> Vec<(usize, Band)> {
        let passes = self.run.passes.iter();
        passes.map(|pass| (pass.step, pass.band)).collect()
    }

    /// Shows this run as `sdf`, in place of the run before.
    fn show(self, sdf: &mut SdfData, outputs: &mut StepOutputs) {
        let Self {
            run,
            kept,
            replay,
            fields,
        } = self;
        outputs.replace(&run);
        sdf.grid = run.grid;
        sdf.sdf = run.result;
        sdf.recipe = run.recipe;
        sdf.kept = kept;
        sdf.replay = Some(replay);
        // Until the output of the step that the preview asks for has been kept, the preview
        // stays as it was.
        let shown = sdf.preview.id();
        let still = sdf.fields.remove(&shown);
        sdf.fields = fields;
        if let Some(still) = still {
            sdf.fields.entry(shown).or_insert(still);
        }
    }
}

/// What the counts say that have come back since the last look.
#[derive(Default)]
struct Arrived {
    /// The largest number of bricks that a step asked for, if that was more than its run's pools
    /// held.
    overflowed: Option<u32>,
    /// What the steps of the latest run found. An older run no longer has the steps that are
    /// asked for now.
    latest: Option<Found>,
    /// The check of the latest run's faces, if that run had every brick that it asked for.
    faces: Option<FaceProbe>,
    /// The latest run that had every brick that it asked for.
    whole: Option<Unshown>,
}

/// What the steps of a run found.
struct Found {
    counts: Vec<StepCount>,
    /// The steps that were counted, in the same order as the counts, each with the band that its
    /// output held.
    steps: Vec<(usize, Band)>,
}

impl Found {
    /// The largest number of bricks that one of the steps asked for.
    fn bricks(&self) -> u32 {
        self.counts
            .iter()
            .map(|count| count.bricks)
            .max()
            .unwrap_or(0)
    }

    /// The steps whose surface still reached past their bricks after all rounds.
    fn leaking(&self) -> impl Iterator<Item = usize> {
        (self.steps.iter().zip(&self.counts))
            .filter(|(_, count)| count.flags.leaked())
            .map(|(&(step, _), _)| step)
    }

    /// Raises `reads` for every step of `keys` that read values which its input on `grid` did
    /// not hold, if those values mattered. The input then holds more, and the steps run again.
    fn raise_reads(&self, entity: Entity, reads: &mut StepReads, keys: &[StepKey], grid: &SdfGrid) {
        let fingerprint = fingerprint(keys);
        let trusted = (self.steps.iter().zip(&self.counts)).take(read_whole_inputs(&self.counts));
        for (running, (&(step, band), count)) in trusted.enumerate() {
            if reads.take_run(fingerprint, running, count.reads, band, grid) {
                debug!(
                    "Step {step} of entity {entity:?} read {:?} past its input; running it \
                     again with its input holding that.",
                    count.reads
                );
            }
        }
    }
}

/// Takes the counts that have come back for the runs of `outputs`.
fn take_arrived(entity: Entity, outputs: &mut StepOutputs, device: &RenderDevice) -> Arrived {
    let latest = outputs.generation;
    let mut arrived = Arrived::default();
    // Take the oldest first, in the order in which they were submitted, so that no run is shown
    // after a later one.
    while let Some(counting) = outputs.counting.front() {
        let Some(counts) = counting.counts.poll(device.wgpu_device()) else {
            break;
        };
        let Counting {
            run,
            faces,
            refused,
            ..
        } = outputs.counting.pop_front().expect("just seen");
        if refused {
            outputs.drop_run(&run.run);
            continue;
        }
        let mut whole = true;
        match counts {
            Ok(counts) => {
                let steps = run.steps();
                let found = Found { counts, steps };
                let overflowed = Some(found.bricks()).filter(|&bricks| bricks > run.run.capacity);
                whole = overflowed.is_none();
                arrived.overflowed = arrived.overflowed.max(overflowed);
                if run.run.generation == latest {
                    arrived.faces = faces.filter(|_| whole);
                    arrived.latest = Some(found);
                }
            }
            // Show this run, because nothing says that it is incomplete.
            Err(error) => {
                error!("Cannot read back how many bricks entity {entity:?}'s steps took: {error}");
            }
        }
        let dropped = match whole {
            true => arrived.whole.replace(run),
            false => Some(run),
        };
        if let Some(dropped) = dropped {
            outputs.drop_run(&dropped.run);
        }
    }
    arrived
}

/// How many steps of a run, from the first one on, read an input that had every brick it asked
/// for, given what each step counted.
///
/// If a step's output is incomplete, the next step reads interpolated values where bricks are
/// missing. It would report these as values that its input should hold, although the next run,
/// with enough room, will hold them anyway.
fn read_whole_inputs(counts: &[StepCount]) -> usize {
    counts
        .iter()
        .position(|count| !count.flags.is_whole())
        .map_or(counts.len(), |step| step + 1)
}

/// The components that `read_counts` reads and writes.
type Counted<'a> = (
    Entity,
    &'a mut SdfData,
    &'a mut StepOutputs,
    &'a mut PipelineStatus,
    &'a VoxelizedSdf,
    Option<&'a mut StepReads>,
    Option<&'a mut GridRoom>,
    Option<&'a mut Fitting>,
);

/// Reads back what the steps of each run asked for and found, and shows the latest run that had
/// room for everything.
///
/// If a run needed more bricks than the pools now hold, it is repeated with enough room. If it
/// had enough, the grid's room is fitted to how far its result reaches. A run that needs more
/// than the limit is not shown, and its [`Fitting`] has the mesh voxelized coarser. If the
/// surface of a step still reached past its bricks after all rounds, this is reported.
pub(super) fn read_counts(limit: BrickLimit, mut query: Query<Counted>) {
    let Some(device) = limit.device() else {
        return;
    };
    let most = limit.most();
    for (entity, mut sdf, mut outputs, mut status, voxelized, mut step_reads, room, mut fitting) in
        query.iter_mut()
    {
        if outputs.counting.is_empty() {
            continue;
        }
        let Arrived {
            overflowed,
            latest,
            faces,
            whole,
        } = take_arrived(entity, &mut outputs, device);
        if let Some(run) = whole {
            run.show(&mut sdf, &mut outputs);
        }
        if let Some(found) = &latest {
            set_leaked(&mut status, found.leaking());
            let keys = outputs.asked.as_ref().map(|asked| &asked.keys);
            if let (Some(reads), Some(keys)) = (step_reads.as_mut(), keys) {
                found.raise_reads(entity, reads, keys, &voxelized.grid);
            }

            let bricks = found.bricks().max(voxelized.bricks().count());
            if let (Some(fitting), Some(keys)) = (&mut fitting, keys) {
                fitting.ran(Ran {
                    steps: fingerprint(keys),
                    scripts: scripts_fingerprint(keys),
                    bands: found.steps.iter().map(|&(_, band)| band).collect(),
                    mesh: voxelized.field.id(),
                    grid: voxelized.grid,
                    resolution: voxelized.resolution(),
                    bricks,
                });
            }
            if bricks > most {
                // This run is never shown. Either the mesh is voxelized coarser for these steps,
                // or on the grid that is being fitted to them, or the steps run again if the
                // limit is raised far enough.
                outputs.past_limit = Some(bricks);
                settle(&mut status, false);
                continue;
            }
        }
        // Only do this if the run needs more than the pools now hold, as a later run may already
        // have asked for more.
        if let Some(bricks) = overflowed.filter(|&bricks| bricks > outputs.asked_capacity) {
            let capacity = with_slack(bricks).min(most);
            info!(
                "Entity {entity:?}'s steps took {bricks} bricks; running them again with room \
                 for {capacity}."
            );
            outputs.capacity = Some(outputs.capacity.unwrap_or(0).max(capacity));
            outputs.asked = None;
            continue;
        }
        // Only use the check if it is about the steps that the room is fitted for now. Other
        // steps have their own run on the way.
        if let (Some(faces), Some(mut room), Some(asked)) = (faces, room, &outputs.asked)
            && room.steps() == Some(fingerprint(&asked.keys))
        {
            room.probe(faces, voxelized.grid);
        }
        let leaking = latest.map_or(0, |found| found.leaking().count());
        if leaking > 0 {
            warn!(
                "{leaking} of entity {entity:?}'s steps still reach past their bricks after \
                 giving them more; the preview marches them carefully, and their surface may \
                 have holes where it is finer than a cell."
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use distill_gpu::FieldFlags;

    use super::*;

    /// Readings count up to and including the first step that ran out of bricks, because the
    /// input of that step was still complete. They do not count for the steps after it, whose
    /// inputs were not.
    #[test]
    fn readings_count_only_from_steps_whose_inputs_were_whole() {
        let count = |flags| StepCount {
            flags: FieldFlags(flags),
            ..default()
        };
        let whole = count(0);
        let overflowed = count(FieldFlags::OVERFLOWED | FieldFlags::NOT_WHOLE);
        let after = count(FieldFlags::NOT_WHOLE);
        assert_eq!(read_whole_inputs(&[whole, whole]), 2);
        assert_eq!(read_whole_inputs(&[whole, overflowed, after, after]), 2);
        assert_eq!(read_whole_inputs(&[overflowed, after]), 1);
        assert_eq!(read_whole_inputs(&[]), 0);
    }
}
