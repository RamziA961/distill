//! How far each of an entity's steps reads its input past its output's band, so each field
//! holds values in bricks as far from its surface as the step after it reads: measured, not
//! declared. A rough look at the steps' result measures it first, from cells' corners; a
//! run whose step read values its input did not hold, where its result depends on them,
//! raises it, and is run again. For the same steps it only grows, so runs settle.

use bevy::prelude::*;
use distill_core::SdfGrid;
use distill_gpu::{Band, Reads};

/// How far each of an entity's steps that run reads its input past its output's band, in
/// model units, in the order they run.
#[derive(Component, Debug, Default)]
pub(crate) struct StepReads {
    /// What the steps compute, as [`super::wanted::Wanted::fingerprint`] gives it.
    steps: Option<u64>,
    /// What a rough look at these steps found, once it is in.
    from_look: Option<Vec<Reads>>,
    /// Until then, what the steps before read, if as many ran.
    from_before: Vec<Reads>,
    /// What runs of these steps found they read past what they were given.
    from_runs: Vec<Reads>,
}

impl StepReads {
    /// Sets what the steps compute, as a number that changes with it, and how many run.
    /// New steps keep what the steps before read, if as many ran, until a look at them is
    /// in: a value dragged reads about as far as it did.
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

    /// How far each of `running` steps reads past its output's band, or nothing known of
    /// them if another number run.
    pub(crate) fn of(&self, running: usize) -> Vec<Reads> {
        let mut reads = self.reads();
        if reads.len() != running {
            reads = vec![Reads::default(); running];
        }
        reads
    }

    /// Takes what a rough look at `steps` found each step that runs reads, in model units. If
    /// they have changed since, it is what the steps before read, if as many ran.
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

    /// Takes what a run of `steps` found its `step`th step that runs read past its input,
    /// on `grid`, where its output held `band`: as far from its input's surface as its
    /// input should hold values, in model units, or none. Returns whether the step now
    /// reads further, if they are still the steps.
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
        // The input should hold a voxel past the furthest value read. A step's input holds
        // its output's band, either way, and as far again as the step reads (see
        // `super::bands::program_bands`).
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
        // A value dragged: as far as before, till its look is in, which may say less.
        steps.set_steps(2, 2);
        assert_eq!(steps.reads(), vec![reads(1.0, 0.0), reads(0.0, 2.0)]);
        steps.take_look(2, &[reads(0.5, 0.0), reads(0.0, 2.0)]);
        assert_eq!(steps.reads(), vec![reads(0.5, 0.0), reads(0.0, 2.0)]);
        // A look at the steps before says how far they read, until these have their own.
        steps.set_steps(4, 2);
        steps.take_look(2, &[reads(0.25, 0.0), reads(0.0, 1.0)]);
        assert_eq!(steps.reads(), vec![reads(0.25, 0.0), reads(0.0, 1.0)]);
        // Another number of steps starts from nothing; a look at as many as before is ignored.
        steps.set_steps(3, 1);
        assert_eq!(steps.reads(), vec![Reads::default()]);
        steps.take_look(2, &[reads(4.0, 4.0), reads(4.0, 4.0)]);
        assert_eq!(steps.reads(), vec![Reads::default()]);
    }

    /// A run that read 4 inside its input, past an output band of 3 voxels, needs its
    /// input to hold a voxel more than that, of which the output's band is given anyway.
    #[test]
    fn a_run_raises_what_a_step_reads_and_only_ever_raises_it() {
        let mut steps = StepReads::default();
        steps.set_steps(1, 1);
        steps.take_look(1, &[reads(1.0, 0.0)]);
        let output = Band::SURFACE;
        assert!(steps.take_run(1, 0, reads(4.0, 0.0), output, &GRID));
        let raised = 4.0 + GRID.voxel_size - 3.0 * GRID.voxel_size;
        assert_eq!(steps.reads(), vec![reads(raised, 0.0)]);
        // Less, or nothing, leaves it.
        assert!(!steps.take_run(1, 0, reads(2.0, 0.0), output, &GRID));
        assert!(!steps.take_run(1, 0, Reads::default(), output, &GRID));
        // A later look does not lower it for the same steps.
        steps.take_look(1, &[reads(0.0, 0.0)]);
        assert_eq!(steps.reads(), vec![reads(raised, 0.0)]);
        // A run of steps gone counts for nothing.
        assert!(!steps.take_run(2, 0, reads(9.0, 9.0), output, &GRID));
    }
}
