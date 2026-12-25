//! What each entity's steps settled on, kept for when they come back, as when one is
//! switched off and on or a value is put back. Steps that need a coarser mesh or more room
//! find so by trial, voxelizing the mesh and running again for each; steps known go
//! straight to where they settled. Each run is still checked as any is, so what no longer
//! holds is put right.

use std::collections::VecDeque;

use bevy::prelude::*;

use super::{
    counts::Restored,
    outputs::StepOutputs,
    reads::StepReads,
    status::PipelineStatus,
    wanted::{StepKey, fingerprint},
};
use crate::{BrickBudget, Coarsened, FieldSource, GridRoom, VoxelResolution};

/// The most sets of steps an entity keeps what they settled on for.
const MOST_KEPT: usize = 32;

/// What an entity's steps settled on, for each set of them it last had, by their
/// fingerprint, the latest last.
#[derive(Component, Default)]
pub(crate) struct SettledSteps(VecDeque<(u64, Settled)>);

/// What a set of steps settled on.
pub(super) struct Settled {
    keys: Vec<StepKey>,
    room: GridRoom,
    reads: StepReads,
    /// The resolution their bricks fit at, if not the one set.
    pub(super) coarsened: Option<Coarsened>,
    /// The bricks each step's output had room for.
    pub(super) capacity: u32,
}

impl SettledSteps {
    /// What the steps of fingerprint `steps` settled on, if they have.
    pub(super) fn get(&self, steps: u64) -> Option<&Settled> {
        let known = self.0.iter().find(|(known, _)| *known == steps);
        known.map(|(_, settled)| settled)
    }

    /// Keeps what the steps of fingerprint `steps` settled on, in place of what they did
    /// before, and drops the oldest past [`MOST_KEPT`].
    fn keep(&mut self, steps: u64, settled: Settled) {
        self.0.retain(|(known, _)| *known != steps);
        self.0.push_back((steps, settled));
        if self.0.len() > MOST_KEPT {
            self.0.pop_front();
        }
    }
}

impl Settled {
    /// Gives `entity` what its steps settled on: its `room`, how far they read, and its
    /// resolution, once the commands are applied.
    pub(super) fn recall(
        &self,
        entity: &mut EntityCommands,
        room: &mut GridRoom,
        reads: &mut StepReads,
    ) {
        *room = self.room.settled();
        *reads = self.reads.clone();
        match self.coarsened {
            // Settled there, so a finer one has been tried or is known not to fit.
            Some(coarsened) => entity.insert((coarsened, Restored(self.keys.clone()))),
            None => entity.remove::<Coarsened>(),
        };
    }
}

/// What `keep_settled` reads and writes of each entity.
type Settling<'a> = (
    &'a PipelineStatus,
    &'a StepOutputs,
    &'a GridRoom,
    &'a StepReads,
    Option<&'a Coarsened>,
    &'a mut SettledSteps,
);

/// Keeps what each entity's steps settle on, as they do.
pub(super) fn keep_settled(mut query: Query<Settling, Changed<PipelineStatus>>) {
    for (status, outputs, room, reads, coarsened, mut settled) in query.iter_mut() {
        let Some(asked) = outputs.asked.as_ref().filter(|_| status.is_settled()) else {
            continue;
        };
        let steps = fingerprint(&asked.keys);
        // Changed since: the room is already for other steps.
        if room.steps() != Some(steps) {
            continue;
        }
        settled.keep(
            steps,
            Settled {
                keys: asked.keys.clone(),
                room: room.settled(),
                reads: reads.clone(),
                coarsened: coarsened.copied(),
                capacity: outputs.asked_capacity,
            },
        );
    }
}

/// Forgets what steps settled on where it no longer applies: on another source, or with
/// another resolution or brick budget set.
pub(super) fn forget_settled(
    resolution: Res<VoxelResolution>,
    budget: Res<BrickBudget>,
    mut query: Query<(&mut SettledSteps, Ref<FieldSource>)>,
) {
    let set_anew = resolution.is_changed() || budget.is_changed();
    for (mut settled, source) in query.iter_mut() {
        if set_anew || source.is_changed() {
            settled.0.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settled(capacity: u32) -> Settled {
        Settled {
            keys: Vec::new(),
            room: GridRoom::default(),
            reads: StepReads::default(),
            coarsened: None,
            capacity,
        }
    }

    /// Steps settled again replace what they settled on before, and the oldest go once
    /// there are too many.
    #[test]
    fn the_latest_steps_are_kept() {
        let mut steps = SettledSteps::default();
        for step in 0..MOST_KEPT as u64 {
            steps.keep(step, settled(1));
        }
        steps.keep(0, settled(2));
        assert_eq!(steps.get(0).map(|known| known.capacity), Some(2));
        assert!(steps.get(1).is_some());

        steps.keep(MOST_KEPT as u64, settled(1));
        assert!(steps.get(1).is_none());
        assert!(steps.get(0).is_some());
        assert_eq!(steps.0.len(), MOST_KEPT);
    }
}
