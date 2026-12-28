//! Fits the grid of each entity to its steps. This decides how much room the grid leaves around
//! the mesh, how fine its voxels are, and how deep the voxelized mesh holds its values.
//!
//! Fitting goes in rounds, each for one set of steps:
//!
//! 1. A rough look finds how far the result of the steps reaches, which gives the room. It also
//!    finds how far each step reads, which gives the bands.
//! 2. A forecast counts the bricks that the steps take in that room, which gives the resolution.
//! 3. The mesh is voxelized, just once, on a grid with all three.
//!
//! A round is always finished, even if the steps change in the meantime. The next round is for
//! the steps as they are then, and only begins once the grid of the last round is shown. So
//! while a value is dragged, the grid follows it, one round behind, however fast the value
//! changes.
//!
//! Corners miss detail that is finer than a cell, so runs check what a round found. A run says
//! how far the result reaches, how far its steps read and how many bricks they took. This has
//! the following effects:
//!
//! - If more room or deeper bands are needed, the bricks are counted again.
//! - If there are too many bricks, the mesh is voxelized coarser.
//! - If a coarsened mesh was fitted for clearly more bricks than the run took, they are counted
//!   again.
//!
//! A run only says something about what it ran: its steps, its bands, and the voxelized mesh
//! that it started from.

use bevy::prelude::*;
use distill_core::SdfGrid;
use distill_gpu::Band;

use super::wanted::StepSet;
use crate::{MeshBand, Sides, gpu::jobs::RequestId, sdf::FieldId};

mod systems;

pub(super) use systems::FittingPlugin;

/// A run is never assumed to take more than this many times the bricks that were counted.
const MOST_UNSEEN: f32 = 2.0;

/// Bricks are only counted again if a run shows that [`Unseen::times`] is smaller by at least
/// this factor. A smaller difference would not make the mesh much finer.
const CLEARLY_FEWER: f32 = 0.9;

/// The progress of fitting an entity's grid to its steps: see the [module](self).
#[derive(Component, Default)]
pub(crate) struct Fitting {
    stage: Stage,
    /// What the grid was last fitted to.
    fitted: Option<Fitted>,
    /// What the last run on the entity's grid took.
    ran: Option<Ran>,
    unseen: Option<Unseen>,
}

/// The stage that a round of fitting is in.
#[derive(Default)]
enum Stage {
    /// No round is under way.
    #[default]
    Idle,
    /// Waiting for a rough look.
    Looking(RequestId),
    /// The rough look at these steps has arrived. The next thing is to count their bricks.
    Looked(StepSet),
    /// Waiting for a forecast.
    Counting(RequestId),
}

/// Everything that a grid is fitted to. If any of it changes, the grid is fitted again.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Needs {
    /// What the steps compute, as a fingerprint.
    pub(super) steps: u64,
    /// The room that the grid leaves around the mesh.
    pub(super) room: Sides,
    /// How much further than the surface's band the voxelized mesh holds its values, and the
    /// same for the output of each step that runs.
    pub(super) mesh_band: MeshBand,
    pub(super) bands: Vec<MeshBand>,
    /// The resolution that is set, and the most bricks that a field may take.
    pub(super) resolution: u32,
    pub(super) most: u32,
}

/// A grid that has been fitted.
struct Fitted {
    needs: Needs,
    /// What the forecast found, or `None` if the bricks could not be counted.
    count: Option<Count>,
    /// How many times the counted bricks a run was assumed to take.
    unseen: f32,
    /// Whether this was a recount, made because a run took clearly fewer bricks.
    recounted: bool,
}

/// What a forecast counted at the resolution that it chose.
#[derive(Clone, Copy, Debug)]
pub(super) struct Count {
    pub(super) resolution: u32,
    /// The number of bricks needed by the field that takes the most, judging by its corners.
    pub(super) corners: u32,
    /// The number of bricks that a run is expected to take.
    pub(super) expected: u32,
}

/// The number of bricks that a run took, and everything that this number depends on.
pub(super) struct Ran {
    /// The fingerprints of the run's steps and of their scripts.
    pub(super) steps: u64,
    pub(super) scripts: u64,
    /// The band that the output of each step held.
    pub(super) bands: Vec<Band>,
    /// The voxelized mesh that the run started from, its grid and its resolution.
    pub(super) mesh: FieldId,
    pub(super) grid: SdfGrid,
    pub(super) resolution: u32,
    /// The largest number of bricks that one of its fields took.
    pub(super) bricks: u32,
}

impl Ran {
    /// Whether this run had the steps that `needs` describes, with each output held as deep as
    /// it says. If the GPU cannot run steps, the run has none. It then has no outputs, and its
    /// bricks are those of the mesh.
    fn is_of(&self, needs: &Needs) -> bool {
        let bands = needs.bands.iter().map(|band| band.on(&self.grid));
        self.steps == needs.steps && (self.bands.is_empty() || self.bands.iter().copied().eq(bands))
    }
}

/// How many times the counted bricks a run took, and which scripts it ran. This is more than 1
/// if there is detail finer than a cell. Forecasts for the same scripts use this number.
/// Otherwise, dragging a value near the limit would voxelize the mesh too finely and then
/// coarser again, on every change.
struct Unseen {
    scripts: u64,
    times: f32,
    /// Set if a run on coarse voxels suggested fewer bricks than a run on finer voxels then
    /// took. Such a run is not believed again for these scripts. Otherwise, every change would
    /// voxelize the mesh finer and then coarser again.
    misled: bool,
}

impl Fitting {
    /// Whether the grid has been fitted to any steps yet. The mesh can only be voxelized after
    /// that.
    pub(crate) fn has_fitted(&self) -> bool {
        self.fitted.is_some()
    }

    /// Whether the grid is fitted to the steps with the fingerprint `steps`, and no round is
    /// under way.
    pub(super) fn is_fitted_to(&self, steps: u64) -> bool {
        matches!(self.stage, Stage::Idle) && self.fitted_to(steps).is_some()
    }

    fn fitted_to(&self, steps: u64) -> Option<&Fitted> {
        (self.fitted.as_ref()).filter(|fitted| fitted.needs.steps == steps)
    }

    /// The number of bricks that a run of the steps with the fingerprint `steps` is expected to
    /// take, if they were counted.
    pub(super) fn expected(&self, steps: u64) -> Option<u32> {
        Some(self.fitted_to(steps)?.count?.expected)
    }

    /// Takes in what a run took.
    pub(super) fn ran(&mut self, ran: Ran) {
        self.ran = Some(ran);
        self.learn();
    }

    /// Ends a round, with the grid `fitted`. The last run only says something about it if the
    /// voxelized mesh is `kept`.
    fn fit(&mut self, fitted: Fitted, kept: bool) {
        self.stage = Stage::Idle;
        self.fitted = Some(fitted);
        if kept {
            // The last run may have had these steps, and ended while their bricks were being
            // counted.
            self.learn();
        } else {
            self.ran = None;
        }
    }

    /// How many times the counted bricks the last run took, if it was a run of what was counted.
    fn shown(&self) -> Option<f32> {
        let (ran, fitted) = (self.ran.as_ref()?, self.fitted.as_ref()?);
        let count = fitted.count?;
        (count.resolution == ran.resolution && ran.is_of(&fitted.needs)).then(|| {
            let times = ran.bricks as f32 / count.corners.max(1) as f32;
            times.clamp(1.0, MOST_UNSEEN)
        })
    }

    /// Makes later forecasts use what the last run took, if it was a run of what was counted.
    fn learn(&mut self) {
        let (Some(times), Some(ran), Some(fitted)) = (self.shown(), &self.ran, &self.fitted) else {
            return;
        };
        let before = (self.unseen.as_ref()).filter(|unseen| unseen.scripts == ran.scripts);
        let misled = before.is_some_and(|unseen| unseen.misled)
            || (fitted.recounted && ran.bricks > fitted.needs.most);
        let times = match before {
            Some(before) if misled => times.max(before.times),
            _ => times,
        };
        self.unseen = Some(Unseen {
            scripts: ran.scripts,
            times,
            misled,
        });
    }

    /// The last run, if it started from the voxelized `mesh` and took more than `most` bricks.
    fn overran(&self, mesh: FieldId, most: u32) -> Option<&Ran> {
        (self.ran.as_ref()).filter(|ran| ran.mesh == mesh && ran.bricks > most)
    }

    /// Whether a run from the voxelized `mesh` has shown that the steps take clearly fewer
    /// bricks than their grid was fitted for, and can be believed.
    fn takes_clearly_fewer(&self, mesh: FieldId) -> bool {
        let of_mesh = self.ran.as_ref().is_some_and(|ran| ran.mesh == mesh);
        let misled = self.unseen.as_ref().is_some_and(|unseen| unseen.misled);
        let fewer = |fitted: &Fitted| {
            let shown = self.shown();
            shown.is_some_and(|times| times < CLEARLY_FEWER * fitted.unseen)
        };
        of_mesh && !misled && self.fitted.as_ref().is_some_and(fewer)
    }

    /// Whether the bricks of the steps with the fingerprint `steps` were counted again because a
    /// run took clearly fewer.
    fn was_recounted(&self, steps: u64) -> bool {
        self.fitted_to(steps).is_some_and(|fitted| fitted.recounted)
    }

    /// How many times the counted bricks a run of `steps` is expected to take.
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
    use crate::sdf::FieldHandle;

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
            numbers: Arc::new([]),
        }
    }

    const DEEP: MeshBand = MeshBand {
        inside: 4.0,
        outside: 0.0,
    };

    /// A grid fitted to steps 1, whose single output holds the surface's band. 800 bricks were
    /// counted at a resolution of 512, and a run is expected to take `unseen` times that.
    fn fitted(unseen: f32) -> Fitting {
        Fitting {
            fitted: Some(Fitted {
                needs: Needs {
                    steps: 1,
                    room: Sides::ZERO,
                    mesh_band: MeshBand::default(),
                    bands: vec![MeshBand::default()],
                    resolution: 512,
                    most: 1000,
                },
                count: Some(Count {
                    resolution: 512,
                    corners: 800,
                    expected: (800.0 * unseen) as u32,
                }),
                unseen,
                recounted: false,
            }),
            ..default()
        }
    }

    /// A run of steps 1, with scripts 7, starting from `mesh`.
    fn run(mesh: &FieldHandle, band: MeshBand, resolution: u32, bricks: u32) -> Ran {
        Ran {
            steps: 1,
            scripts: 7,
            bands: vec![band.on(&GRID)],
            mesh: mesh.id(),
            grid: GRID,
            resolution,
            bricks,
        }
    }

    /// If a run takes more bricks than its forecast said, later forecasts take this into account
    /// for the same scripts with other values. It does not apply to other scripts, which have
    /// detail of their own.
    #[test]
    fn detail_a_forecast_missed_is_expected_of_the_same_scripts_alone() {
        let mesh = FieldHandle::new();
        let mut fitting = fitted(1.0);
        // If the resolution or the bands differ from what was counted, the run says nothing
        // about the count.
        fitting.ran(run(&mesh, MeshBand::default(), 256, 1200));
        assert_eq!(fitting.unseen(&steps(1, 7)), 1.0);
        fitting.ran(run(&mesh, DEEP, 512, 1200));
        assert_eq!(fitting.unseen(&steps(1, 7)), 1.0);
        fitting.ran(run(&mesh, MeshBand::default(), 512, 1200));
        assert_eq!(fitting.unseen(&steps(2, 7)), 1.5);
        assert_eq!(fitting.unseen(&steps(3, 8)), 1.0);
    }

    /// A run only counts against the voxelized mesh that it started from. It only counts against
    /// needs that have the same steps and bands.
    #[test]
    fn a_run_says_nothing_of_another_mesh_or_other_bands() {
        let (mesh, again) = (FieldHandle::new(), FieldHandle::new());
        let mut fitting = fitted(1.0);
        fitting.ran(run(&mesh, DEEP, 512, 1200));
        let needs = fitting.fitted.as_ref().unwrap().needs.clone();
        assert!(fitting.overran(mesh.id(), 1200).is_none());
        assert!(fitting.overran(again.id(), 1000).is_none());
        let ran = fitting.overran(mesh.id(), 1000).unwrap();
        assert!(!ran.is_of(&needs));
        let deep = Needs {
            bands: vec![DEEP],
            ..needs.clone()
        };
        assert!(ran.is_of(&deep));
        assert!(!ran.is_of(&Needs { steps: 2, ..deep }));
        assert!(run(&mesh, MeshBand::default(), 512, 1200).is_of(&needs));
    }

    /// Bricks are counted again if a run took clearly fewer than expected. They are not if it
    /// took slightly fewer, or more.
    #[test]
    fn clearly_fewer_bricks_than_expected_are_noticed() {
        let mesh = FieldHandle::new();
        for (bricks, fewer) in [(800, true), (1150, false), (1200, false), (1500, false)] {
            let mut fitting = fitted(1.5);
            fitting.ran(run(&mesh, MeshBand::default(), 512, bricks));
            let found = fitting.takes_clearly_fewer(mesh.id());
            assert_eq!(found, fewer, "{bricks} bricks");
        }
    }

    /// If a run of the previous steps comes back while the new steps are being counted, it does
    /// not show that the new steps take fewer bricks. A run of the new steps does, even if it
    /// came back before they were counted.
    #[test]
    fn only_a_run_of_the_steps_fitted_shows_them_to_take_fewer() {
        let mesh = FieldHandle::new();
        let next = |steps| {
            let mut next = fitted(1.5).fitted.unwrap();
            next.needs.steps = steps;
            next
        };
        let mut fitting = fitted(1.5);
        fitting.ran(run(&mesh, MeshBand::default(), 512, 800));
        fitting.fit(next(2), true);
        assert!(!fitting.takes_clearly_fewer(mesh.id()));

        let mut fitting = fitted(1.5);
        let ran = run(&mesh, MeshBand::default(), 512, 800);
        fitting.ran(Ran { steps: 2, ..ran });
        assert!(!fitting.takes_clearly_fewer(mesh.id()));
        fitting.fit(next(2), true);
        assert!(fitting.takes_clearly_fewer(mesh.id()));
        assert!(!fitting.takes_clearly_fewer(FieldHandle::new().id()));
        // For another mesh, it says nothing.
        fitting.fit(next(2), false);
        assert!(!fitting.takes_clearly_fewer(mesh.id()));
    }

    /// If a recount leads to a run that takes too many bricks, later runs that show fewer are no
    /// longer believed for those scripts, whatever their values.
    #[test]
    fn scripts_that_misled_a_recount_are_not_recounted() {
        let mesh = FieldHandle::new();
        let mut fitting = fitted(1.0);
        fitting.fitted.as_mut().unwrap().recounted = true;
        fitting.ran(run(&mesh, MeshBand::default(), 512, 1200));
        assert_eq!(fitting.unseen(&steps(2, 7)), 1.5);
        fitting.fit(fitted(1.5).fitted.unwrap(), false);
        fitting.ran(run(&mesh, MeshBand::default(), 512, 800));
        assert!(!fitting.takes_clearly_fewer(mesh.id()));
        assert_eq!(fitting.unseen(&steps(2, 7)), 1.5);
        assert_eq!(fitting.unseen(&steps(2, 8)), 1.0);
    }

    /// If the GPU cannot run steps, a run has none, but still counts for the mesh.
    #[test]
    fn a_run_of_no_steps_counts_for_the_mesh() {
        let mesh = FieldHandle::new();
        let mut ran = run(&mesh, MeshBand::default(), 512, 1200);
        ran.bands.clear();
        assert!(ran.is_of(&fitted(1.0).fitted.unwrap().needs));
    }
}
