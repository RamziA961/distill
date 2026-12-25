//! The fields an entity's runs write, from run to run: which are shown, which are spare for
//! the next, and how steep each is.

use std::collections::{HashMap, HashSet, VecDeque};

use bevy::{prelude::*, render::renderer::RenderDevice};
use distill_core::SdfGrid;
use distill_gpu::{Band, SteepnessProbe};

use super::{
    SdfPipeline,
    counts::Counting,
    fields::{Shown, shown},
    job::PendingRun,
    status::PipelineStatus,
    wanted::StepKey,
};
use crate::{
    MAX_MARCH_STEEPNESS, VoxelizedSdf,
    sdf::{FieldHandle, FieldId, SdfData},
};

/// What a run is asked for, compared to decide whether the steps must run again.
#[derive(Debug, PartialEq)]
pub(super) struct Asked {
    /// What each step computes.
    pub(super) keys: Vec<StepKey>,
    /// How far from its surface each step's output holds values in bricks, by step.
    pub(super) bands: Vec<Band>,
    /// The step whose output is kept for the preview, if it needs one kept.
    pub(super) preview: Option<usize>,
}

impl Asked {
    /// Whether a run asked for this gives all that `wanted` asks for. One that kept an
    /// output no longer previewed does.
    pub(super) fn covers(&self, wanted: &Self) -> bool {
        self.keys == wanted.keys
            && self.bands == wanted.bands
            && (wanted.preview.is_none() || self.preview == wanted.preview)
    }
}

/// The fields an entity's runs write, and how steep they are.
#[derive(Component, Default)]
pub(super) struct StepOutputs {
    /// The grid the fields are for; a new grid needs new fields.
    pub(super) grid: Option<SdfGrid>,
    /// The result of the last run shown, if a step wrote it.
    pub(super) result: Option<FieldHandle>,
    /// Fields nothing shows or reads, for the next run to write: a run is spread over
    /// frames, so it never writes one that is shown. Let go of once settled.
    pub(super) spare: Vec<FieldHandle>,
    /// Fields a run replaced, wrote on its way, or wrote without room for all of it, spare
    /// once nothing shows them.
    pub(super) released: Vec<FieldHandle>,
    /// Which steps run, as last asked for.
    pub(super) running: Vec<bool>,
    /// What the last run was asked for; `None` for the steps to run again whatever it was.
    pub(super) asked: Option<Asked>,
    /// The bricks that run took, if more than the limit then, so that it was not shown.
    pub(super) past_limit: Option<u32>,
    /// The step whose output the preview field holds after the last run shown, and the
    /// field.
    pub(super) previewed: Option<(usize, FieldHandle)>,
    /// The voxelized mesh the last run shown started from, on the SDF's grid: the mesh
    /// being voxelized again may be half written, or on another grid.
    pub(super) mesh: Option<FieldHandle>,
    /// How steep each field a step wrote is, as last measured, which the status reports.
    /// The voxelized mesh is a true distance, so it is not measured.
    pub(super) steepness: HashMap<FieldId, f32>,
    /// The fields a run has been asked to write since they were last measured, whose
    /// measure says nothing of what they now hold. The preview marches them as carefully
    /// as any field until a measure of what they hold comes back.
    pub(super) unmeasured: HashSet<FieldId>,
    /// Counts the runs asked for, so a measure can be told from one of an older run.
    pub(super) generation: u64,
    /// The run that last wrote each field, by its generation.
    pub(super) written: HashMap<FieldId, u64>,
    /// Measures of how steep the fields runs wrote are, on their way back from the GPU,
    /// each with its run's generation and the fields in the order it measures them.
    pub(super) measuring: Vec<(u64, SteepnessProbe, Vec<FieldId>)>,
    /// The bricks a step's output may hold, once a run has needed more than the first
    /// guess.
    pub(super) capacity: Option<u32>,
    /// The bricks each step's output of the last run asked for held.
    pub(super) asked_capacity: u32,
    /// The runs not shown yet, oldest first, until what their steps asked for and found is
    /// back from the GPU.
    pub(super) counting: VecDeque<Counting>,
}

impl StepOutputs {
    /// Starts anew for a mesh voxelized on `grid`, unless it is the grid the fields are
    /// for: every step runs again, into fields of its size.
    pub(super) fn start_on(&mut self, grid: SdfGrid) {
        if self.grid != Some(grid) {
            *self = Self {
                grid: Some(grid),
                generation: self.generation,
                // The old grid's, still shown.
                released: std::mem::take(&mut self.released),
                ..default()
            };
        }
    }

    /// Whether the last run gives all that `wanted` asks for, with at most `most` bricks
    /// allowed: not if it was dropped for taking more than were, and now they are.
    pub(super) fn covers(&self, wanted: &Asked, most: u32) -> bool {
        self.asked.as_ref().is_some_and(|last| last.covers(wanted))
            && self.past_limit.is_none_or(|bricks| bricks > most)
    }

    /// Counts a new run, which from now on the GPU may be writing `kept` for, and returns
    /// its generation.
    pub(super) fn start_run(&mut self, kept: impl Iterator<Item = FieldId>) -> u64 {
        self.generation += 1;
        for field in kept {
            self.written.insert(field, self.generation);
            self.unmeasured.insert(field);
        }
        self.generation
    }

    /// Takes the fields `run` wrote in place of those of the run before, which are released.
    pub(super) fn replace(&mut self, run: &PendingRun) {
        let result = (!run.passes.is_empty()).then(|| run.result.clone());
        // Reported as last measured until its own measure is back.
        if let (Some(old), Some(new)) = (&self.result, &result)
            && let Some(&steepness) = self.steepness.get(&old.id())
            && self.unmeasured.contains(&new.id())
        {
            self.steepness.insert(new.id(), steepness);
        }
        let result = std::mem::replace(&mut self.result, result);
        let previewed = std::mem::replace(&mut self.previewed, run.preview.clone());
        self.released.extend(result);
        self.released.extend(previewed.map(|(_, field)| field));
        self.mesh = Some(run.source.clone());
    }

    /// Releases the fields `run` wrote, which are not to be shown.
    pub(super) fn drop_run(&mut self, run: &PendingRun) {
        let result = (!run.passes.is_empty()).then(|| run.result.clone());
        self.released.extend(result);
        self.released
            .extend(run.preview.clone().map(|(_, field)| field));
    }

    /// Whether every measure and count of the runs asked for is back.
    pub(super) fn is_read_back(&self) -> bool {
        self.measuring.is_empty() && self.counting.is_empty()
    }

    /// Takes how steep `fields`, written by run `generation`, are: `None` where they could
    /// not be measured. Only a measure of what a field holds now counts.
    pub(super) fn measured(
        &mut self,
        generation: u64,
        fields: &[FieldId],
        found: Option<Vec<f32>>,
    ) {
        for (index, field) in fields.iter().enumerate() {
            if self.written.get(field) != Some(&generation) {
                continue;
            }
            // Not measured: left marched as carefully as any field, and reported as last
            // measured.
            if let Some(&steepness) = found.as_ref().and_then(|found| found.get(index)) {
                self.steepness.insert(*field, steepness);
                self.unmeasured.remove(field);
            }
        }
    }
}

/// Lets go of the fields of an entity whose mesh is to be voxelized again, on a grid grown
/// for its steps' room or refitted for their bricks, but for the one its
/// preview draws until the new grid's first run is back: the voxelized mesh's, the steps'
/// outputs, and those kept to compute them again. So while it is voxelized again the GPU
/// holds the new grid's fields and that one, not every field of both.
pub(super) fn forget_old_grid(
    mut commands: Commands,
    mut removed: RemovedComponents<VoxelizedSdf>,
    mut query: Query<(&mut SdfData, &mut StepOutputs)>,
) {
    for entity in removed.read() {
        let Ok((mut sdf, mut outputs)) = query.get_mut(entity) else {
            continue;
        };
        let preview = sdf.preview.id();
        sdf.fields.retain(|id, _| *id == preview);
        sdf.replay = None;
        sdf.kept.clear();
        // Its handles name the old grid's fields, which the render world then forgets:
        // all but the one still shown, let go of once it no longer is.
        *outputs = StepOutputs {
            generation: outputs.generation,
            released: vec![sdf.preview.clone()],
            ..default()
        };
        // A run on the old grid not yet back is not wanted.
        commands.entity(entity).remove::<PendingRun>();
    }
}

/// Reads back each measure of how steep a run's fields are that has arrived. A field whose
/// measure cannot be read stays marched as carefully as any field is.
pub(super) fn read_steepness(
    device: Option<Res<RenderDevice>>,
    mut query: Query<(Entity, &mut StepOutputs)>,
) {
    let Some(device) = device else {
        return;
    };
    for (entity, mut outputs) in query.iter_mut() {
        if outputs.measuring.is_empty() {
            continue;
        }
        let mut arrived = Vec::new();
        outputs.measuring.retain(|(generation, probe, fields)| {
            match probe.poll(device.wgpu_device()) {
                None => return true,
                Some(Ok(found)) => arrived.push((*generation, fields.clone(), Some(found))),
                Some(Err(error)) => {
                    error!("Cannot measure how steep entity {entity:?}'s fields are: {error}");
                    arrived.push((*generation, fields.clone(), None));
                }
            }
            false
        });
        for (generation, fields, found) in arrived {
            outputs.measured(generation, &fields, found);
        }
    }
}

/// Points the preview at the chosen step's output, once a run has kept it, and says how
/// steep it and the result are. A field a run has been asked to write since it was last
/// measured is marched as carefully as any field is, and reported as last measured, or as
/// a distance before its first measure.
pub(super) fn update_preview(mut query: Query<(&mut SdfData, &StepOutputs, Option<&SdfPipeline>)>) {
    for (mut sdf, outputs, pipeline) in query.iter_mut() {
        let asked = pipeline.and_then(|pipeline| pipeline.preview);
        let preview = match shown(&outputs.running, asked) {
            Shown::Result => sdf.sdf.clone(),
            Shown::Mesh => outputs.mesh.clone().unwrap_or_else(|| sdf.preview.clone()),
            Shown::Step(step) => match &outputs.previewed {
                Some((kept, field)) if *kept == step => field.clone(),
                // Until a run keeps it, the preview shows what it showed.
                _ => sdf.preview.clone(),
            },
        };
        // Not measured: the voxelized mesh, which is a true distance, or not back yet.
        let measured = |field: &FieldHandle| *outputs.steepness.get(&field.id()).unwrap_or(&1.0);
        let result = measured(&sdf.sdf);
        let previewed = if outputs.unmeasured.contains(&preview.id()) {
            MAX_MARCH_STEEPNESS
        } else {
            measured(&preview)
        };
        if sdf.preview != preview {
            sdf.preview = preview;
        }
        if sdf.steepness != result || sdf.preview_steepness != previewed {
            sdf.steepness = result;
            sdf.preview_steepness = previewed;
        }
    }
}

/// Makes the fields runs replaced spare once nothing shows them, for the next run to write,
/// and lets go of the spare ones once settled: so a value dragged writes the same few
/// fields over, and a pipeline left alone holds only what it shows.
pub(super) fn release_fields(mut query: Query<(&mut SdfData, &mut StepOutputs, &PipelineStatus)>) {
    for (mut sdf, mut outputs, status) in query.iter_mut() {
        if !outputs.released.is_empty() {
            let shown = [sdf.sdf.id(), sdf.preview.id()];
            let outputs = &mut *outputs;
            let free = |field: &mut FieldHandle| !shown.contains(&field.id());
            let freed: Vec<_> = outputs.released.extract_if(.., free).collect();
            for field in &freed {
                if sdf.fields.contains_key(&field.id()) {
                    sdf.fields.remove(&field.id());
                }
            }
            outputs.spare.extend(freed);
        }
        if status.is_settled() && !outputs.spare.is_empty() {
            let StepOutputs {
                spare,
                steepness,
                unmeasured,
                written,
                ..
            } = &mut *outputs;
            for field in spare.drain(..) {
                steepness.remove(&field.id());
                unmeasured.remove(&field.id());
                written.remove(&field.id());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field's name, kept by nothing.
    fn field() -> FieldId {
        FieldHandle::new().id()
    }

    /// `outputs` once run `generation` has been asked to write `fields`, as `queue_runs`
    /// leaves them.
    fn ask_to_write(outputs: &mut StepOutputs, generation: u64, fields: &[FieldId]) {
        assert_eq!(outputs.start_run(fields.iter().copied()), generation);
    }

    #[test]
    fn a_field_asked_to_be_written_again_waits_for_its_own_measure() {
        let (a, b) = (field(), field());
        let mut outputs = StepOutputs::default();
        ask_to_write(&mut outputs, 1, &[a, b]);
        outputs.measured(1, &[a, b], Some(vec![1.0, 2.0]));
        assert_eq!(outputs.steepness, HashMap::from([(a, 1.0), (b, 2.0)]));
        assert!(outputs.unmeasured.is_empty());

        // Run 2 rewrites `a` only. Until its measure is back, `a` is unmeasured but keeps
        // its last measure for the status; `b` is untouched.
        ask_to_write(&mut outputs, 2, &[a]);
        assert_eq!(outputs.unmeasured, HashSet::from([a]));
        assert_eq!(outputs.steepness[&a], 1.0);

        // A measure from run 1 arriving late says nothing of what run 2 wrote.
        outputs.measured(1, &[a], Some(vec![5.0]));
        assert_eq!(outputs.unmeasured, HashSet::from([a]));
        assert_eq!(outputs.steepness[&a], 1.0);

        outputs.measured(2, &[a], Some(vec![4.0]));
        assert!(outputs.unmeasured.is_empty());
        assert_eq!(outputs.steepness, HashMap::from([(a, 4.0), (b, 2.0)]));
    }

    /// A run dropped for the limit is asked for again once the limit allows it, and not
    /// before.
    #[test]
    fn a_run_past_the_limit_runs_again_once_the_limit_allows_it() {
        let asked = || Asked {
            keys: vec![StepKey::Pass],
            bands: vec![Band::SURFACE],
            preview: None,
        };
        let mut outputs = StepOutputs::default();
        assert!(!outputs.covers(&asked(), 1000));
        outputs.asked = Some(asked());
        assert!(outputs.covers(&asked(), 1000));
        outputs.past_limit = Some(1200);
        assert!(outputs.covers(&asked(), 1000));
        assert!(!outputs.covers(&asked(), 1200));
    }

    #[test]
    fn measures_count_whatever_order_they_arrive_in() {
        let a = field();
        let mut outputs = StepOutputs::default();
        ask_to_write(&mut outputs, 1, &[a]);
        ask_to_write(&mut outputs, 2, &[a]);
        outputs.measured(2, &[a], Some(vec![3.0]));
        outputs.measured(1, &[a], Some(vec![8.0]));
        assert_eq!(outputs.steepness[&a], 3.0);
        assert!(outputs.unmeasured.is_empty());
    }

    #[test]
    fn a_measure_that_fails_leaves_the_field_unmeasured_and_its_last_measure_reported() {
        let a = field();
        let mut outputs = StepOutputs::default();
        ask_to_write(&mut outputs, 1, &[a]);
        outputs.measured(1, &[a], Some(vec![2.0]));
        ask_to_write(&mut outputs, 2, &[a]);
        outputs.measured(2, &[a], None);
        assert_eq!(outputs.unmeasured, HashSet::from([a]));
        assert_eq!(outputs.steepness[&a], 2.0);
    }
}
