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
//! or deeper bands are counted again; too many bricks have the mesh voxelized coarser; and
//! clearly fewer than a coarsened mesh was fitted for are counted again. A run says so only
//! of what it ran: its steps, its bands and the voxelized mesh it started from.

use bevy::prelude::*;
use distill_core::SdfGrid;
use distill_gpu::Band;

use super::wanted::StepSet;
use crate::{MeshBand, Sides, render_jobs::RequestId, sdf::FieldId};

mod systems;

pub(super) use systems::FittingPlugin;

/// The most times the bricks counted a run is thought to take.
const MOST_UNSEEN: f32 = 2.0;

/// How much smaller a run must show [`Unseen::times`] to be for bricks to be counted again:
/// less would not make the mesh much finer.
const CLEARLY_FEWER: f32 = 0.9;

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
    /// How many times the bricks counted a run was thought to take.
    unseen: f32,
    /// Whether they were counted again for a run that took clearly fewer.
    recounted: bool,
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

/// The bricks a run took, and all that they follow from.
pub(super) struct Ran {
    /// The fingerprints of its steps, and of their scripts.
    pub(super) steps: u64,
    pub(super) scripts: u64,
    /// The band the output of each step that ran held.
    pub(super) bands: Vec<Band>,
    /// The voxelized mesh it started from, its grid and its resolution.
    pub(super) mesh: FieldId,
    pub(super) grid: SdfGrid,
    pub(super) resolution: u32,
    /// The most bricks a field of it took.
    pub(super) bricks: u32,
}

impl Ran {
    /// Whether it ran the steps `needs` is of, each output held as deep as it says. One that
    /// ran none, as where the GPU cannot, holds no outputs, and is of the mesh's bricks.
    fn is_of(&self, needs: &Needs) -> bool {
        let bands = needs.bands.iter().map(|band| band.on(&self.grid));
        self.steps == needs.steps && (self.bands.is_empty() || self.bands.iter().copied().eq(bands))
    }
}

/// How many times the bricks counted a run took, more than 1 where detail is finer than a
/// cell, and the scripts it was of. Forecasts of the same scripts go by it, so a value
/// dragged near the limit does not have the mesh voxelized too finely, and then coarser,
/// on every change.
struct Unseen {
    scripts: u64,
    times: f32,
    /// Whether a run on coarse voxels has shown fewer than one on finer voxels then took: it
    /// is not believed again, or every change would have the mesh voxelized finer and back.
    misled: bool,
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

    /// Takes what a run took.
    pub(super) fn ran(&mut self, ran: Ran) {
        self.ran = Some(ran);
        self.learn();
    }

    /// Ends a round with the grid `fitted`. The last run says nothing of it unless the
    /// voxelized mesh is `kept`.
    fn fit(&mut self, fitted: Fitted, kept: bool) {
        self.stage = Stage::Idle;
        self.fitted = Some(fitted);
        if kept {
            // It may have run these steps while their bricks were counted.
            self.learn();
        } else {
            self.ran = None;
        }
    }

    /// How many times the bricks counted the last run took, if it is of what was counted.
    fn shown(&self) -> Option<f32> {
        let (ran, fitted) = (self.ran.as_ref()?, self.fitted.as_ref()?);
        let count = fitted.count?;
        (count.resolution == ran.resolution && ran.is_of(&fitted.needs)).then(|| {
            let times = ran.bricks as f32 / count.corners.max(1) as f32;
            times.clamp(1.0, MOST_UNSEEN)
        })
    }

    /// Has forecasts go by what the last run took, if it is of what was counted.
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

    /// The last run, if it started from the voxelized `mesh` and took more than `most`
    /// bricks.
    fn overran(&self, mesh: FieldId, most: u32) -> Option<&Ran> {
        (self.ran.as_ref()).filter(|ran| ran.mesh == mesh && ran.bricks > most)
    }

    /// Whether a run from the voxelized `mesh` has shown the steps fitted to take clearly
    /// fewer bricks than their grid was fitted for, and may be believed.
    fn takes_clearly_fewer(&self, mesh: FieldId) -> bool {
        let of_mesh = self.ran.as_ref().is_some_and(|ran| ran.mesh == mesh);
        let misled = self.unseen.as_ref().is_some_and(|unseen| unseen.misled);
        let fewer = |fitted: &Fitted| {
            let shown = self.shown();
            shown.is_some_and(|times| times < CLEARLY_FEWER * fitted.unseen)
        };
        of_mesh && !misled && self.fitted.as_ref().is_some_and(fewer)
    }

    /// Whether the bricks of the steps of fingerprint `steps` were counted again for a run
    /// that took clearly fewer.
    fn was_recounted(&self, steps: u64) -> bool {
        self.fitted_to(steps).is_some_and(|fitted| fitted.recounted)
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
        }
    }

    const DEEP: MeshBand = MeshBand {
        inside: 4.0,
        outside: 0.0,
    };

    /// Fitted to steps 1, whose one output holds the surface's band, with 800 bricks counted
    /// at 512 and a run thought to take `unseen` times that.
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

    /// A run of steps 1, of scripts 7, from `mesh`.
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

    /// What a run took past its forecast counts for the same scripts with other values, not
    /// for others, whose detail is their own.
    #[test]
    fn detail_a_forecast_missed_is_expected_of_the_same_scripts_alone() {
        let mesh = FieldHandle::new();
        let mut fitting = fitted(1.0);
        // At another resolution than was counted, or with other bands, a run says nothing of
        // the count.
        fitting.ran(run(&mesh, MeshBand::default(), 256, 1200));
        assert_eq!(fitting.unseen(&steps(1, 7)), 1.0);
        fitting.ran(run(&mesh, DEEP, 512, 1200));
        assert_eq!(fitting.unseen(&steps(1, 7)), 1.0);
        fitting.ran(run(&mesh, MeshBand::default(), 512, 1200));
        assert_eq!(fitting.unseen(&steps(2, 7)), 1.5);
        assert_eq!(fitting.unseen(&steps(3, 8)), 1.0);
    }

    /// A run counts against the voxelized mesh it started from alone, and against needs only
    /// if its steps and their bands are theirs.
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

    /// Bricks are counted again once a run shows clearly fewer than were expected, not a few
    /// fewer, nor more.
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

    /// A run of the steps before, back while these are counted, does not say these take fewer;
    /// one of these does, though it came back before they were counted.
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
        // On another mesh, it says nothing.
        fitting.fit(next(2), false);
        assert!(!fitting.takes_clearly_fewer(mesh.id()));
    }

    /// Once a recount has had a run take too many, runs that show fewer are not believed of
    /// those scripts, whatever their values.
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

    /// Where the GPU cannot run steps, a run is of none, and still counts for the mesh.
    #[test]
    fn a_run_of_no_steps_counts_for_the_mesh() {
        let mesh = FieldHandle::new();
        let mut ran = run(&mesh, MeshBand::default(), 512, 1200);
        ran.bands.clear();
        assert!(ran.is_of(&fitted(1.0).fitted.unwrap().needs));
    }
}
