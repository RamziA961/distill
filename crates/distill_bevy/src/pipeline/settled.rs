//! What each entity's steps settled on, kept for when they come back, as when one is
//! switched off and on or a value is put back. Steps that need a coarser mesh or more room
//! find so by trial, voxelizing the mesh and running again for each; steps known go
//! straight to where they settled. Each run is still checked as any is, so what no longer
//! holds is put right.

use std::collections::VecDeque;

use bevy::prelude::*;

use super::{
    counts::{Refitted, with_slack},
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
    pub(super) room: GridRoom,
    pub(super) reads: StepReads,
    pub(super) fitted: Fitted,
    /// Room for the bricks each step's output took.
    pub(super) capacity: u32,
}

/// The resolution a set of steps is known to fit at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Fitted {
    /// The one set.
    AsSet,
    /// Coarser, as these steps took too many bricks when finer.
    Coarser(Coarsened),
    /// Not known: the mesh was already coarser, for other steps or for its own bricks, and
    /// these might fit finer.
    Unknown,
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

impl Fitted {
    /// What steps settled on `coarsened` are known to fit at, given whether it is for them.
    fn new(coarsened: Option<&Coarsened>, for_these: bool) -> Self {
        match coarsened {
            None => Self::AsSet,
            Some(&coarsened) if for_these => Self::Coarser(coarsened),
            Some(_) => Self::Unknown,
        }
    }

    /// The resolution to voxelize an entity at that now is `coarsened`, given the one set.
    pub(super) fn resolution(self, coarsened: Option<&Coarsened>, set: VoxelResolution) -> u32 {
        match self {
            Self::AsSet => set.0,
            Self::Coarser(coarsened) => Coarsened::resolution(Some(&coarsened), set),
            Self::Unknown => Coarsened::resolution(coarsened, set),
        }
    }

    /// Has `entity`, whose steps are now those of `keys`, voxelized at this from now on.
    pub(super) fn recall(self, entity: &mut EntityCommands, keys: Vec<StepKey>) {
        match self {
            Self::AsSet => {
                entity.remove::<Coarsened>();
            }
            Self::Coarser(coarsened) => {
                let restored = true;
                entity.insert((coarsened, Refitted { keys, restored }));
            }
            Self::Unknown => {}
        }
    }
}

/// What `keep_settled` reads and writes of each entity.
type Settling<'a> = (
    &'a PipelineStatus,
    &'a StepOutputs,
    &'a GridRoom,
    &'a StepReads,
    Option<&'a Coarsened>,
    Option<&'a Refitted>,
    &'a mut SettledSteps,
);

/// Keeps what each entity's steps settle on, as they do.
pub(super) fn keep_settled(mut query: Query<Settling, Changed<PipelineStatus>>) {
    for (status, outputs, room, reads, coarsened, refitted, mut settled) in query.iter_mut() {
        let Some(asked) = outputs.asked.as_ref().filter(|_| status.is_settled()) else {
            continue;
        };
        let steps = fingerprint(&asked.keys);
        // Changed since: the room is already for other steps.
        if room.steps() != Some(steps) {
            continue;
        }
        let Some(room) = room.settled() else {
            continue;
        };
        let for_these = refitted.is_some_and(|refitted| refitted.keys == asked.keys);
        settled.keep(
            steps,
            Settled {
                room,
                reads: reads.clone(),
                fitted: Fitted::new(coarsened, for_these),
                capacity: with_slack(outputs.taken),
            },
        );
    }
}

/// Forgets what steps settled on where it no longer applies: on another source, or with
/// another resolution or brick budget set, under which what did not fit may.
pub(super) fn forget_settled(
    mut commands: Commands,
    resolution: Res<VoxelResolution>,
    budget: Res<BrickBudget>,
    mut query: Query<(Entity, &mut SettledSteps, Ref<FieldSource>)>,
) {
    let set_anew = resolution.is_changed() || budget.is_changed();
    for (entity, mut settled, source) in query.iter_mut() {
        if set_anew || source.is_changed() {
            settled.0.clear();
            commands.entity(entity).remove::<Refitted>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settled(capacity: u32) -> Settled {
        Settled {
            room: GridRoom::default(),
            reads: StepReads::default(),
            fitted: Fitted::AsSet,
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
