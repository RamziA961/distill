//! Fitting each entity's grid to its steps: the room it leaves around the mesh, how fine
//! its voxels are, and how deep the voxelized mesh holds its values.
//!
//! It goes in rounds, each for one set of steps. A rough look finds where their result
//! reaches, which gives the room, and how far each step reads, which gives the bands. A
//! forecast then counts the bricks they take in that room, which gives the resolution. Only
//! then is the mesh voxelized, once, on a grid with all three.
//!
//! A round begun is finished though the steps change meanwhile, and the next is for the
//! steps as they then are; nor does one begin before the grid of the last is shown. So a
//! value dragged has its grid follow it, a round behind, however fast it changes.
//!
//! Runs check what a round found, as corners miss detail finer than a cell: a run says how
//! far the result reaches, how far its steps read and how many bricks they took. More room
//! or deeper bands are counted again; too many bricks have the mesh voxelized coarser.

use bevy::prelude::*;
use distill_core::SdfGrid;

use super::wanted::StepSet;
use crate::{MeshBand, Sides, render_jobs::RequestId};

mod systems;

pub(super) use systems::FittingPlugin;

/// The most times the bricks counted a run is thought to take.
const MOST_UNSEEN: f32 = 2.0;

/// How far fitting an entity's grid to its steps has got: see the [module](self).
#[derive(Component, Default)]
pub(crate) struct Fitting {
    stage: Stage,
    /// What the grid was last fitted to.
    fitted: Option<Fitted>,
    /// What the last run on the entity's grid took.
    ran: Option<Ran>,
    unseen: Option<Unseen>,
}

/// Where a round of fitting is.
#[derive(Default)]
enum Stage {
    /// None is under way.
    #[default]
    Idle,
    /// Waiting for a rough look.
    Looking(RequestId),
    /// The look at these steps is in: their bricks are to be counted.
    Looked(StepSet),
    /// Waiting for a forecast.
    Counting(RequestId),
}

/// All that a grid is fitted to: it is fitted again when any of it changes.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Needs {
    /// What the steps compute, by their fingerprint.
    pub(super) steps: u64,
    /// The room the grid leaves around the mesh.
    pub(super) room: Sides,
    /// How much further than the surface's band the voxelized mesh holds, and the output of
    /// each step that runs.
    pub(super) mesh_band: MeshBand,
    pub(super) bands: Vec<MeshBand>,
    /// The resolution set, and the most bricks a field may take.
    pub(super) resolution: u32,
    pub(super) most: u32,
}

/// A grid fitted.
struct Fitted {
    needs: Needs,
    /// What the forecast found, unless the bricks could not be counted.
    count: Option<Count>,
}

/// What a forecast counted at the resolution it chose.
#[derive(Clone, Copy, Debug)]
pub(super) struct Count {
    pub(super) resolution: u32,
    /// The bricks the field that takes the most needs, as its corners show.
    pub(super) corners: u32,
    /// Those a run is thought to take.
    pub(super) expected: u32,
}

/// The bricks a run took.
struct Ran {
    steps: u64,
    grid: SdfGrid,
    bricks: u32,
}

/// How many times the bricks counted a run took, more than 1 where detail is finer than a
/// cell, and the scripts it was of. Forecasts of the same scripts go by it, so a value
/// dragged near the limit does not have the mesh voxelized too finely, and then coarser,
/// on every change.
struct Unseen {
    scripts: u64,
    times: f32,
}

impl Fitting {
    /// Whether the grid has been fitted to some steps, so that the mesh can be voxelized.
    pub(crate) fn has_fitted(&self) -> bool {
        self.fitted.is_some()
    }

    /// Whether the grid is fitted to the steps of fingerprint `steps`, with nothing under
    /// way.
    pub(super) fn is_fitted_to(&self, steps: u64) -> bool {
        matches!(self.stage, Stage::Idle) && self.fitted_to(steps).is_some()
    }

    fn fitted_to(&self, steps: u64) -> Option<&Fitted> {
        (self.fitted.as_ref()).filter(|fitted| fitted.needs.steps == steps)
    }

    /// The bricks a run of the steps of fingerprint `steps` is thought to take, if counted.
    pub(super) fn expected(&self, steps: u64) -> Option<u32> {
        Some(self.fitted_to(steps)?.count?.expected)
    }

    /// Takes the `bricks` a run on `grid`, voxelized at `resolution`, took, of the steps of
    /// this fingerprint and these scripts.
    pub(super) fn ran(
        &mut self,
        (steps, scripts): (u64, u64),
        grid: SdfGrid,
        resolution: u32,
        bricks: u32,
    ) {
        let count = (self.fitted_to(steps)).and_then(|fitted| fitted.count);
        if let Some(count) = count.filter(|count| count.resolution == resolution) {
            let times = bricks as f32 / count.corners.max(1) as f32;
            self.unseen = Some(Unseen {
                scripts,
                times: times.clamp(1.0, MOST_UNSEEN),
            });
        }
        self.ran = Some(Ran {
            steps,
            grid,
            bricks,
        });
    }

    /// The bricks the last run took on `grid`, if more than `most`.
    fn overran(&self, grid: &SdfGrid, most: u32) -> Option<&Ran> {
        (self.ran.as_ref()).filter(|ran| ran.grid == *grid && ran.bricks > most)
    }

    /// How many times the bricks counted of `steps` a run of them is thought to take.
    fn unseen(&self, steps: &StepSet) -> f32 {
        (self.unseen.as_ref())
            .filter(|unseen| unseen.scripts == steps.scripts)
            .map_or(1.0, |unseen| unseen.times)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    const GRID: SdfGrid = SdfGrid {
        min: Vec3::ZERO,
        voxel_size: 0.5,
        resolution: UVec3::splat(64),
    };

    fn steps(fingerprint: u64, scripts: u64) -> StepSet {
        StepSet {
            fingerprint,
            scripts,
            programs: Arc::new([]),
        }
    }

    /// What a run took past its forecast counts for the same scripts with other values, not
    /// for others, whose detail is their own.
    #[test]
    fn detail_a_forecast_missed_is_expected_of_the_same_scripts_alone() {
        let mut fitting = Fitting {
            fitted: Some(Fitted {
                needs: Needs {
                    steps: 1,
                    room: Sides::ZERO,
                    mesh_band: MeshBand::default(),
                    bands: Vec::new(),
                    resolution: 512,
                    most: 1000,
                },
                count: Some(Count {
                    resolution: 512,
                    corners: 800,
                    expected: 800,
                }),
            }),
            ..default()
        };
        // At another resolution than was counted, a run says nothing of the count.
        fitting.ran((1, 7), GRID, 256, 1200);
        assert_eq!(fitting.unseen(&steps(1, 7)), 1.0);
        fitting.ran((1, 7), GRID, 512, 1200);
        assert_eq!(fitting.unseen(&steps(2, 7)), 1.5);
        assert_eq!(fitting.unseen(&steps(3, 8)), 1.0);
        assert!(fitting.overran(&GRID, 1000).is_some());
        assert!(fitting.overran(&GRID, 1200).is_none());
    }
}
