//! At which depths each of an entity's steps reads its input, so each field holds values in
//! bricks at the depths the step after it reads: measured, not declared. A rough look at the
//! steps' result measures it first, from cells' corners; a run whose step read values its
//! input did not hold, where its result depends on them, adds those, and is run again. For
//! the same steps they only grow, so runs settle.

use bevy::prelude::*;
use distill_core::SdfGrid;
use distill_gpu::{Band, Depths, ReadMap};

/// At which depths a step reads its input, in model units.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct StepRead {
    /// By how deep its result is, as a rough look found, if one is in.
    map: Option<ReadMap>,
    /// Those runs found it needs besides.
    found: Depths,
}

impl StepRead {
    /// The depths its input should hold for its output to be exact at its surface and at
    /// `depths`: the same, as far as is known, for a step not looked at.
    pub(crate) fn read_for(&self, depths: Depths) -> Depths {
        let surface = Depths::range(0.0, 0.0);
        let read = depths
            .ranges()
            .iter()
            .chain(surface.ranges())
            .map(|&[low, high]| match &self.map {
                Some(map) => map.read_for(low, high),
                None => Depths::range(low, high),
            });
        read.fold(self.found, |all, depths| all.and(depths))
    }
}

/// At which depths each of an entity's steps that run reads its input, in the order they
/// run.
#[derive(Component, Debug, Default)]
pub(crate) struct StepReads {
    /// What the steps compute, as [`super::run::Wanted::fingerprint`] gives it.
    steps: Option<u64>,
    /// What a rough look at these steps found, once it is in.
    from_look: Option<Vec<Option<ReadMap>>>,
    /// Until then, what the steps before read, if as many ran.
    from_before: Vec<StepRead>,
    /// What runs of these steps found they read and were not given.
    from_runs: Vec<Depths>,
}

impl StepReads {
    /// Sets what the steps compute, as a number that changes with it, and how many run.
    /// New steps keep what the steps before read, if as many ran, until a look at them is
    /// in: a value dragged reads about as deep as it did.
    pub(crate) fn set_steps(&mut self, steps: u64, running: usize) {
        if self.steps == Some(steps) {
            return;
        }
        let before = self.reads();
        self.from_before = if before.len() == running {
            before
        } else {
            vec![StepRead::default(); running]
        };
        self.from_look = None;
        self.from_runs = vec![Depths::NONE; running];
        self.steps = Some(steps);
    }

    /// At which depths each step that runs reads its input.
    pub(crate) fn reads(&self) -> Vec<StepRead> {
        let runs = self.from_runs.iter().copied();
        match &self.from_look {
            Some(look) => (look.iter().zip(runs))
                .map(|(map, found)| StepRead {
                    map: map.clone(),
                    found,
                })
                .collect(),
            None => (self.from_before.iter().zip(runs))
                .map(|(before, found)| StepRead {
                    map: before.map.clone(),
                    found: before.found.and(found),
                })
                .collect(),
        }
    }

    /// Takes at which depths a rough look at `steps` found each step that runs reads, if
    /// they are still the steps.
    pub(crate) fn take_look(&mut self, steps: u64, found: Vec<Option<ReadMap>>) {
        if self.steps == Some(steps) && found.len() == self.from_runs.len() {
            self.from_look = Some(found);
        }
    }

    /// Takes the depths of its input, in model units, that a run of `steps` on `grid` found
    /// its `step`th step that runs read and was not given, if any. Returns whether the step
    /// now reads more, if they are still the steps.
    pub(crate) fn take_run(
        &mut self,
        steps: u64,
        step: usize,
        unheld: Depths,
        grid: &SdfGrid,
    ) -> bool {
        if self.steps != Some(steps) {
            return false;
        }
        let Some(from_run) = self.from_runs.get_mut(step) else {
            return false;
        };
        // The input should hold them and a voxel past either end, which it does as it holds
        // the surface's band about any depth.
        let within = (Band::SURFACE_VOXELS - 1.0) * grid.voxel_size;
        let found = unheld.map(|low, high| {
            if high - low > 2.0 * within {
                [low + within, high - within]
            } else {
                [(low + high) / 2.0; 2]
            }
        });
        if from_run.cover(&found, 0.01 * grid.voxel_size) {
            return false;
        }
        *from_run = from_run.and(found);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRID: SdfGrid = SdfGrid {
        min: Vec3::ZERO,
        voxel_size: 0.5,
        resolution: UVec3::splat(64),
    };

    fn at(low: f32, high: f32) -> Depths {
        Depths::range(low, high)
    }

    /// What the `step`th step reads for its surface.
    fn read(steps: &StepReads, step: usize) -> Depths {
        steps.reads()[step].read_for(Depths::NONE)
    }

    #[test]
    fn a_step_not_looked_at_reads_as_deep_as_its_output_holds() {
        let step = StepRead::default();
        assert_eq!(step.read_for(Depths::NONE), at(0.0, 0.0));
        assert_eq!(step.read_for(at(2.0, 3.0)), at(0.0, 0.0).and(at(2.0, 3.0)));
    }

    #[test]
    fn new_steps_read_as_deep_as_those_before_until_a_look_says() {
        let mut steps = StepReads::default();
        steps.set_steps(1, 2);
        assert!(steps.take_run(1, 1, at(4.0, 4.0), &GRID));
        let deep = at(0.0, 0.0).and(at(4.0, 4.0));
        assert_eq!((read(&steps, 0), read(&steps, 1)), (at(0.0, 0.0), deep));
        // A value dragged: as deep as before, till its look is in, which may say less.
        steps.set_steps(2, 2);
        assert_eq!(read(&steps, 1), deep);
        // A look at steps gone, or at another number of them, is ignored.
        steps.take_look(1, vec![None, None]);
        steps.take_look(2, vec![None]);
        assert_eq!(read(&steps, 1), deep);
        steps.take_look(2, vec![None, None]);
        assert_eq!(read(&steps, 1), at(0.0, 0.0));
        // Another number of steps starts from nothing.
        steps.take_run(2, 1, at(4.0, 4.0), &GRID);
        steps.set_steps(3, 1);
        assert_eq!(read(&steps, 0), at(0.0, 0.0));
    }

    /// A run that read 4 to 8 inside its input needs it to hold a voxel past either end,
    /// of which the band of 3 voxels held about any depth gives as much.
    #[test]
    fn a_run_adds_the_depths_a_step_read_and_only_ever_adds() {
        let mut steps = StepReads::default();
        steps.set_steps(1, 1);
        assert!(steps.take_run(1, 0, at(-8.0, -4.0), &GRID));
        let raised = at(-7.0, -5.0).and(at(0.0, 0.0));
        assert_eq!(read(&steps, 0), raised);
        // Some of the same, or nothing, leaves it.
        assert!(!steps.take_run(1, 0, at(-7.0, -5.0), &GRID));
        assert!(!steps.take_run(1, 0, Depths::NONE, &GRID));
        // A later look does not take it away for the same steps.
        steps.take_look(1, vec![None]);
        assert_eq!(read(&steps, 0), raised);
        // A run of steps gone counts for nothing.
        assert!(!steps.take_run(2, 0, at(9.0, 9.0), &GRID));
        // Apart from those it had, both are held, and nothing between.
        assert!(steps.take_run(1, 0, at(9.0, 9.0), &GRID));
        assert_eq!(read(&steps, 0), raised.and(at(9.0, 9.0)));
    }
}
