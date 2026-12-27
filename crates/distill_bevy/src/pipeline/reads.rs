//! How far each of an entity's steps reads its input past its output's band. Each field can then
//! hold values in bricks as far from its surface as the next step reads.
//!
//! This is measured, and not declared by the steps. A rough look at the result measures it
//! first, from the corners of cells. If a step then reads values in a run that its input did not
//! hold, and its result depends on them, the distance is raised and the steps run again. For the
//! same steps it can only grow, so the runs settle.

use bevy::prelude::*;
use distill_core::SdfGrid;
use distill_gpu::{Band, Reads};

/// How far each step that runs reads its input past its output's band, in model units, in the
/// order in which they run.
#[derive(Component, Debug, Default)]
pub(crate) struct StepReads {
    /// What the steps compute, as given by [`super::wanted::Wanted::fingerprint`].
    steps: Option<u64>,
    /// What a rough look at these steps found, once it has arrived.
    from_look: Option<Vec<Reads>>,
    /// Until then, how far the previous steps read, if the same number of them ran.
    from_before: Vec<Reads>,
    /// How far past what they were given the steps read, according to runs of them.
    from_runs: Vec<Reads>,
}

impl StepReads {
    /// Sets what the steps compute, as a number that changes when they do, and how many of them
    /// run. New steps start with what the previous steps read, if the same number of them ran,
    /// until the look at the new steps has arrived. While a value is dragged, a step reads about
    /// as far as it did before.
    pub(crate) fn set_steps(&mut self, steps: u64, running: usize) {
        if self.steps == Some(steps) {
            return;
        }
        let before = self.reads();
        self.from_before = if before.len() == running {
            before
        } else {
            vec![Reads::default(); running]
        };
        self.from_look = None;
        self.from_runs = vec![Reads::default(); running];
        self.steps = Some(steps);
    }

    /// How far each step that runs reads past its output's band.
    pub(crate) fn reads(&self) -> Vec<Reads> {
        let estimate = self.from_look.as_ref().unwrap_or(&self.from_before);
        estimate
            .iter()
            .zip(&self.from_runs)
            .map(|(estimate, found)| estimate.max(*found))
            .collect()
    }

    /// How far each of `running` steps reads past its output's band. If the number of steps has
    /// changed, nothing is known about them.
    pub(crate) fn of(&self, running: usize) -> Vec<Reads> {
        let mut reads = self.reads();
        if reads.len() != running {
            reads = vec![Reads::default(); running];
        }
        reads
    }

    /// Takes in how far each step that runs reads, in model units, as found by a rough look at
    /// `steps`. If the steps have changed since, this is used as what the previous steps read,
    /// if the same number of them ran.
    pub(crate) fn take_look(&mut self, steps: u64, found: &[Reads]) {
        if found.len() != self.from_runs.len() {
            return;
        }
        if self.steps == Some(steps) {
            self.from_look = Some(found.to_vec());
        } else {
            self.from_before = found.to_vec();
        }
    }

    /// Takes in what a run of `steps` on `grid` found for the step at position `step` among
    /// those that run, whose output held `band`. `found` says how far from its input's surface
    /// the step read values that its input did not hold, in model units, if any. Returns whether
    /// the step now reads further. This is only possible if these are still the current steps.
    pub(crate) fn take_run(
        &mut self,
        steps: u64,
        step: usize,
        found: Reads,
        band: Band,
        grid: &SdfGrid,
    ) -> bool {
        if self.steps != Some(steps) {
            return false;
        }
        let before = self.reads();
        let Some(from_run) = self.from_runs.get_mut(step) else {
            return false;
        };
        // The input should hold values one voxel past the furthest value that was read. It
        // already holds as much as the output's band on either side, plus as far as the step was
        // known to read (see `super::bands::program_bands`).
        let given = band.inside.max(band.outside) * grid.voxel_size;
        let past = |units: f32| {
            if units > 0.0 {
                (units + grid.voxel_size - given).max(0.0)
            } else {
                0.0
            }
        };
        *from_run = from_run.max(Reads {
            inside: past(found.inside),
            outside: past(found.outside),
        });
        self.reads() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reads(inside: f32, outside: f32) -> Reads {
        Reads { inside, outside }
    }

    const GRID: SdfGrid = SdfGrid {
        min: Vec3::ZERO,
        voxel_size: 0.5,
        resolution: UVec3::splat(64),
    };

    #[test]
    fn new_steps_read_as_far_as_those_before_until_a_look_says() {
        let mut steps = StepReads::default();
        steps.set_steps(1, 2);
        assert_eq!(steps.reads(), vec![Reads::default(); 2]);
        steps.take_look(1, &[reads(1.0, 0.0), reads(0.0, 2.0)]);
        assert_eq!(steps.reads(), vec![reads(1.0, 0.0), reads(0.0, 2.0)]);
        // While a value is dragged, this stays as it was until the new look has arrived, which
        // may find less.
        steps.set_steps(2, 2);
        assert_eq!(steps.reads(), vec![reads(1.0, 0.0), reads(0.0, 2.0)]);
        steps.take_look(2, &[reads(0.5, 0.0), reads(0.0, 2.0)]);
        assert_eq!(steps.reads(), vec![reads(0.5, 0.0), reads(0.0, 2.0)]);
        // A look at the previous steps shows how far these read, until they have a look of their
        // own.
        steps.set_steps(4, 2);
        steps.take_look(2, &[reads(0.25, 0.0), reads(0.0, 1.0)]);
        assert_eq!(steps.reads(), vec![reads(0.25, 0.0), reads(0.0, 1.0)]);
        // If the number of steps changes, nothing is known. A look at the previous number of
        // steps is ignored.
        steps.set_steps(3, 1);
        assert_eq!(steps.reads(), vec![Reads::default()]);
        steps.take_look(2, &[reads(4.0, 4.0), reads(4.0, 4.0)]);
        assert_eq!(steps.reads(), vec![Reads::default()]);
    }

    /// This run read 4 inside its input, past an output band of 3 voxels. Its input has to hold
    /// one voxel more than that, and the output's band is already part of it.
    #[test]
    fn a_run_raises_what_a_step_reads_and_only_ever_raises_it() {
        let mut steps = StepReads::default();
        steps.set_steps(1, 1);
        steps.take_look(1, &[reads(1.0, 0.0)]);
        let output = Band::SURFACE;
        assert!(steps.take_run(1, 0, reads(4.0, 0.0), output, &GRID));
        let raised = 4.0 + GRID.voxel_size - 3.0 * GRID.voxel_size;
        assert_eq!(steps.reads(), vec![reads(raised, 0.0)]);
        // If a run reads less, or nothing, this does not change.
        assert!(!steps.take_run(1, 0, reads(2.0, 0.0), output, &GRID));
        assert!(!steps.take_run(1, 0, Reads::default(), output, &GRID));
        // A later look does not lower it for the same steps.
        steps.take_look(1, &[reads(0.0, 0.0)]);
        assert_eq!(steps.reads(), vec![reads(raised, 0.0)]);
        // A run of steps that are gone does not count.
        assert!(!steps.take_run(2, 0, reads(9.0, 9.0), output, &GRID));
    }
}
