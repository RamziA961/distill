//! What each run's steps asked for and found, read back from the GPU, and what follows: the
//! run shown, if it had room for all it asked for; the mesh voxelized coarser when the bricks pass their limit; the
//! steps run again with room for more bricks, or with inputs that hold what they read.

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
    /// The check of its result's faces, if its entity has room to fit to it. The room is
    /// given it once the counts say the run had every brick it asked for: a result with
    /// some missing does not reach where it should.
    pub(super) faces: Option<FaceProbe>,
}

/// What a run wrote, not shown until its counts say it had room for every brick it asked for:
/// one that had not lacks parts of the model, and a step that measures distances again makes
/// the rest of it reach where it should not.
pub(super) struct Unshown {
    pub(super) run: PendingRun,
    /// The fields it kept, by the step whose output each holds.
    pub(super) kept: Vec<(usize, Arc<SparseSdf>)>,
    pub(super) replay: Replay,
    /// The voxelized mesh's field and each it kept.
    pub(super) fields: HashMap<FieldId, Arc<SparseSdf>>,
}

impl Unshown {
    /// The steps it ran, in order, each with the band its output held.
    fn steps(&self) -> Vec<(usize, Band)> {
        let passes = self.run.passes.iter();
        passes.map(|pass| (pass.step, pass.band)).collect()
    }

    /// Shows it as `sdf`, in place of the run before.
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
        // Until the step the preview asks for is kept, it shows what it showed.
        let shown = sdf.preview.id();
        let still = sdf.fields.remove(&shown);
        sdf.fields = fields;
        if let Some(still) = still {
            sdf.fields.entry(shown).or_insert(still);
        }
    }
}

/// What the counts that came back since the last look say.
#[derive(Default)]
struct Arrived {
    /// The most bricks a step asked for past what its run's pools held.
    overflowed: Option<u32>,
    /// What the latest run's steps found. An older run's are not the ones asked for now.
    latest: Option<Found>,
    /// The check of the latest run's faces, if it had every brick it asked for.
    faces: Option<FaceProbe>,
    /// The last run that had every brick it asked for.
    whole: Option<Unshown>,
}

/// What the steps of a run found.
struct Found {
    counts: Vec<StepCount>,
    /// The steps counted, in the order they are, each with the band its output held.
    steps: Vec<(usize, Band)>,
}

impl Found {
    /// The most bricks one of its steps asked for.
    fn bricks(&self) -> u32 {
        self.counts
            .iter()
            .map(|count| count.bricks)
            .max()
            .unwrap_or(0)
    }

    /// The steps whose surface still reached past their bricks after their rounds.
    fn leaking(&self) -> impl Iterator<Item = usize> {
        (self.steps.iter().zip(&self.counts))
            .filter(|(_, count)| count.flags.leaked())
            .map(|(&(step, _), _)| step)
    }

    /// Raises `reads` where a step of `keys` read values its input on `grid` did not hold,
    /// and those mattered: its input then holds more, and the steps run again.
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

/// Takes the counts of `outputs`' runs that have come back.
fn take_arrived(entity: Entity, outputs: &mut StepOutputs, device: &RenderDevice) -> Arrived {
    let latest = outputs.generation;
    let mut arrived = Arrived::default();
    // Oldest first, as they were submitted, so none is shown after a later one.
    while let Some(counting) = outputs.counting.front() {
        let Some(counts) = counting.counts.poll(device.wgpu_device()) else {
            break;
        };
        let Counting { run, faces, .. } = outputs.counting.pop_front().expect("just seen");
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
            // Shown, as nothing says it is not whole.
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

/// How many of a run's steps, from the first, read inputs with every brick they asked for,
/// given what each counted: past a step whose output is not whole, the step after reads
/// interpolated values where bricks are missing, and would count them as values its input
/// should hold, though the run with room for them will hold them.
fn read_whole_inputs(counts: &[StepCount]) -> usize {
    counts
        .iter()
        .position(|count| !count.flags.is_whole())
        .map_or(counts.len(), |step| step + 1)
}

/// What `read_counts` reads and writes of each entity.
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

/// Reads back what each run's steps asked for and found, and shows the last that had room for
/// all of it. A run that needed more than the pools now hold is run again with room, and one
/// that had room has its room in the grid fitted to where its result reaches. One that needs
/// more than the limit is not shown: its [`Fitting`] has the mesh voxelized coarser. A step
/// whose surface still reached past its bricks after its rounds is reported.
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
                // Never shown: the mesh is to be voxelized coarser for them, or on the grid
                // being fitted to them, or they run again should the limit rise past them.
                outputs.past_limit = Some(bricks);
                settle(&mut status, false);
                continue;
            }
        }
        // Past what the pools now hold: a later run may already have asked for more.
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
        // Of the steps the room is now fitted for: others' own run is on its way.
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

    /// Readings count up to and including the first step that ran out of bricks, whose
    /// own input was whole, and not from the steps after, whose inputs were not.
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
