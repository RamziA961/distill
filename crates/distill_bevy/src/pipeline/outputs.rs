//! The fields that an entity's runs write. This keeps track, from run to run, of which fields
//! are shown, which are spare for the next run, and how steep each is.

use std::collections::{HashMap, HashSet, VecDeque};

use bevy::{prelude::*, render::renderer::RenderDevice};
use distill_core::SdfGrid;
use distill_gpu::{Band, SteepnessProbe};

use super::{
    counts::Counting,
    fields::{Shown, shown},
    job::PendingRun,
    status::PipelineStatus,
    wanted::StepKey,
};
use crate::{
    VoxelizedSdf,
    preview::MAX_MARCH_STEEPNESS,
    sdf::{FieldAt, FieldHandle, FieldId, SdfData},
};

/// What a run is asked for. This is compared to decide whether the steps have to run again.
#[derive(Debug, PartialEq)]
pub(super) struct Asked {
    /// What each step computes.
    pub(super) keys: Vec<StepKey>,
    /// How far from its surface each step's output holds values in bricks, by step.
    pub(super) bands: Vec<Band>,
    /// The step whose output is kept for the preview, if one has to be.
    pub(super) preview: Option<usize>,
}

impl Asked {
    /// Whether a run that was asked for this provides everything that `wanted` asks for. It may
    /// also have kept an output that is no longer previewed.
    pub(super) fn covers(&self, wanted: &Self) -> bool {
        self.keys == wanted.keys
            && self.bands == wanted.bands
            && (wanted.preview.is_none() || self.preview == wanted.preview)
    }
}

/// The fields that an entity's runs write, and how steep they are.
#[derive(Component, Default)]
pub(super) struct StepOutputs {
    /// The grid that the fields are for. A new grid needs new fields.
    pub(super) grid: Option<SdfGrid>,
    /// The result of the last run that was shown, if a step wrote it.
    pub(super) result: Option<FieldHandle>,
    /// Fields that nothing shows or reads, for the next run to write. A run is spread over
    /// frames, so it must never write a field that is shown. These are dropped once the pipeline
    /// has settled.
    pub(super) spare: Vec<FieldHandle>,
    /// Fields that a run replaced, only used on its way, or wrote without enough room. They
    /// become spare once nothing shows them.
    pub(super) released: Vec<FieldHandle>,
    /// Which steps run, as they were last asked for.
    pub(super) running: Vec<bool>,
    /// The one of these steps whose output is previewed, if it is not the last.
    pub(super) previewing: Option<usize>,
    /// What the last run was asked for. If this is `None`, the steps run again in any case.
    pub(super) asked: Option<Asked>,
    /// The number of bricks that the last run took, if that was more than the limit at the time.
    /// The run was then not shown.
    pub(super) past_limit: Option<u32>,
    /// The step whose output the preview field has held since the last run that was shown, and
    /// the field.
    pub(super) previewed: Option<(usize, FieldHandle)>,
    /// The voxelized mesh that the last run that was shown started from, on the SDF's grid. If
    /// the mesh is being voxelized again, the new one may be only half written, or on another
    /// grid.
    pub(super) mesh: Option<FieldHandle>,
    /// How steep each field written by a step is, as it was last measured. The status reports
    /// this. The voxelized mesh is a true distance, so it is not measured.
    pub(super) steepness: HashMap<FieldId, f32>,
    /// The fields that a run has been asked to write since they were last measured. Their last
    /// measurement says nothing about what they hold now. The preview marches them as carefully
    /// as it does any unknown field, until a new measurement comes back.
    pub(super) unmeasured: HashSet<FieldId>,
    /// Counts the runs that were asked for, so that a measurement from an older run can be
    /// recognised.
    pub(super) generation: u64,
    /// The number of the run that last wrote each field.
    pub(super) written: HashMap<FieldId, u64>,
    /// Measurements of how steep the fields are that runs wrote, on their way back from the GPU.
    /// Each comes with the number of its run, and with the fields in the order in which they are
    /// measured.
    pub(super) measuring: Vec<(u64, SteepnessProbe, Vec<FieldId>)>,
    /// How many bricks a step's output may hold. This is set once a run has needed more than the
    /// first guess.
    pub(super) capacity: Option<u32>,
    /// How many bricks each step's output had room for in the last run that was asked for.
    pub(super) asked_capacity: u32,
    /// The runs that are not shown yet, oldest first. They wait until what their steps asked for
    /// and found is back from the GPU.
    pub(super) counting: VecDeque<Counting>,
}

impl StepOutputs {
    /// Starts again for a mesh voxelized on `grid`, unless the fields are already for that grid.
    /// Every step then runs again, into fields of the new size.
    pub(super) fn start_on(&mut self, grid: SdfGrid) {
        if self.grid != Some(grid) {
            *self = Self {
                grid: Some(grid),
                generation: self.generation,
                // These are from the old grid, and still shown.
                released: std::mem::take(&mut self.released),
                ..default()
            };
        }
    }

    /// Whether the last run provides everything that `wanted` asks for, if at most `most` bricks
    /// are allowed. It does not if it was dropped for taking more bricks than were allowed then,
    /// and that many are allowed now.
    pub(super) fn covers(&self, wanted: &Asked, most: u32) -> bool {
        self.asked.as_ref().is_some_and(|last| last.covers(wanted))
            && self.past_limit.is_none_or(|bricks| bricks > most)
    }

    /// Counts a new run, and returns its number. From now on, the GPU may be writing the fields
    /// `kept`.
    pub(super) fn start_run(&mut self, kept: impl Iterator<Item = FieldId>) -> u64 {
        self.generation += 1;
        for field in kept {
            self.written.insert(field, self.generation);
            self.unmeasured.insert(field);
        }
        self.generation
    }

    /// Puts the fields that `run` wrote in place of those of the run before, which are released.
    pub(super) fn replace(&mut self, run: &PendingRun) {
        let result = (!run.passes.is_empty()).then(|| run.result.clone());
        // Report the last measurement until the field's own is back.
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

    /// Releases the fields that `run` wrote, because they are not going to be shown.
    pub(super) fn drop_run(&mut self, run: &PendingRun) {
        let result = (!run.passes.is_empty()).then(|| run.result.clone());
        self.released.extend(result);
        self.released
            .extend(run.preview.clone().map(|(_, field)| field));
    }

    /// Whether the measurements and counts of all runs that were asked for are back.
    pub(super) fn is_read_back(&self) -> bool {
        self.measuring.is_empty() && self.counting.is_empty()
    }

    /// Takes in how steep `fields` are, which the run with the number `generation` wrote.
    /// `found` is `None` if they could not be measured. Only a measurement of what a field holds
    /// now counts.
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
            // If it was not measured, the field is still marched as carefully as any unknown
            // field, and its last measurement is still reported.
            if let Some(&steepness) = found.as_ref().and_then(|found| found.get(index)) {
                self.steepness.insert(*field, steepness);
                self.unmeasured.remove(field);
            }
        }
    }
}

/// Lets go of the fields of an entity whose mesh is about to be voxelized again on another grid,
/// either because its steps need more room or because their bricks were refitted.
///
/// This covers the voxelized mesh's field, the steps' outputs, and those that were kept for
/// computing them again. The only exception is the field that the preview draws, which stays
/// until the first run on the new grid is back. The GPU then holds only that field and those of
/// the new grid, instead of all the fields of both.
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
        // These handles refer to the old grid's fields. The render world forgets those once the
        // handles are gone, except for the one that is still shown, which is dropped later.
        *outputs = StepOutputs {
            generation: outputs.generation,
            released: vec![sdf.preview.clone()],
            ..default()
        };
        // If a run on the old grid is not back yet, it is no longer wanted.
        commands.entity(entity).remove::<PendingRun>();
    }
}

/// Reads back the measurements of how steep a run's fields are, once they have arrived. If one
/// cannot be read, its field is still marched as carefully as any unknown field.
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

/// Points the preview at the output of the chosen step, once a run has kept it, and says how
/// steep it and the result are.
///
/// If a run has been asked to write a field since it was last measured, the field is marched as
/// carefully as any unknown field. What is reported is its last measurement or, before the first
/// one, the steepness of a distance.
pub(super) fn update_preview(mut query: Query<(&mut SdfData, &StepOutputs)>) {
    for (mut sdf, outputs) in query.iter_mut() {
        let preview = match shown(&outputs.running, outputs.previewing) {
            Shown::Result => sdf.sdf.clone(),
            Shown::Mesh => outputs.mesh.clone().unwrap_or_else(|| sdf.preview.clone()),
            Shown::Step(step) => match &outputs.previewed {
                Some((kept, field)) if *kept == step => field.clone(),
                // Until a run has kept it, the preview stays as it was.
                _ => sdf.preview.clone(),
            },
        };
        // If there is no measurement, this is either the voxelized mesh, which is a true
        // distance, or a field whose measurement is not back yet.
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
        // A step past the end stands for the last one.
        let step = (outputs.previewing).filter(|&step| step < outputs.running.len());
        let at = step.map_or(FieldAt::Result, FieldAt::Step);
        // While the mesh is voxelized again, no steps have been asked for yet, and what is drawn stays.
        if outputs.asked.is_some() && sdf.previewed != at {
            sdf.previewed = at;
        }
        if sdf.steepness != result || sdf.preview_steepness != previewed {
            sdf.steepness = result;
            sdf.preview_steepness = previewed;
        }
    }
}

/// Makes the fields that runs replaced spare once nothing shows them, so that the next run can
/// write them. Once the pipeline has settled, the spare fields are dropped. While a value is
/// dragged, the same few fields are therefore written over and over, and a pipeline that is left
/// alone only holds what it shows.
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

    /// The ID of a field that nothing keeps.
    fn field() -> FieldId {
        FieldHandle::new().id()
    }

    /// Changes `outputs` in the same way as `queue_runs` does when it asks the run with the
    /// number `generation` to write `fields`.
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

        // Run 2 only writes `a` again. Until its measurement is back, `a` counts as unmeasured
        // but keeps its last measurement for the status. `b` does not change.
        ask_to_write(&mut outputs, 2, &[a]);
        assert_eq!(outputs.unmeasured, HashSet::from([a]));
        assert_eq!(outputs.steepness[&a], 1.0);

        // A late measurement from run 1 says nothing about what run 2 wrote.
        outputs.measured(1, &[a], Some(vec![5.0]));
        assert_eq!(outputs.unmeasured, HashSet::from([a]));
        assert_eq!(outputs.steepness[&a], 1.0);

        outputs.measured(2, &[a], Some(vec![4.0]));
        assert!(outputs.unmeasured.is_empty());
        assert_eq!(outputs.steepness, HashMap::from([(a, 4.0), (b, 2.0)]));
    }

    /// A run that was dropped because of the limit is asked for again once the limit allows it,
    /// but not before.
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
