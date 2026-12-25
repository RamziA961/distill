//! How many bricks a run of an entity's steps would take, counted at cells' corners alone
//! on the very grid it would run on, in the render world: the corners are what a run gives
//! bricks by. So the mesh is voxelized at a resolution its steps fit at the first time,
//! rather than run there to find that they do not.
//!
//! Bricks a run gives past its corners, for detail finer than a cell, are not counted, so a
//! run is still checked, and the mesh voxelized again should it take too many.

use bevy::{
    ecs::system::{
        SystemParamItem,
        lifetimeless::{Read, SRes},
    },
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_core::SdfGrid;

use super::{
    corners::{Bands, CornersCounts, CornersPlan, CornersRun, Gpu},
    fitting::{Count, Needs},
    wanted::StepSet,
};
use crate::{
    Coarsened, FieldSource, MeshBand,
    render_jobs::{Encoder, RenderJob, RequestId, add_render_jobs},
    steps::SharedSteps,
    voxelization::{FittedGrid, GpuVoxelizer, fits_gpu},
};

/// The most resolutions tried: each is fitted to the count before, so the second mostly
/// fits.
const MOST_TRIES: u32 = 6;

/// The least fine the resolution the mesh has may be and be kept, as a fraction of the one
/// its steps' bricks ask for.
const KEPT_FROM: f64 = 0.9;

pub(super) struct ForecastPlugin;

impl Plugin for ForecastPlugin {
    fn build(&self, app: &mut App) {
        add_render_jobs::<ForecastJob>(app);
    }
}

/// Asks for a forecast of the bricks an entity's steps take, until it is in.
#[derive(Component, Clone)]
pub(super) struct Forecast {
    pub(super) request: RequestId,
    pub(super) steps: StepSet,
    /// What the grid is to be fitted to.
    pub(super) needs: Needs,
    /// The band to voxelize the mesh with, at least as deep as its first step needs: deeper,
    /// as it may be now, only if that fits.
    pub(super) holds: MeshBand,
    /// The resolution the mesh is voxelized at now, kept if the steps fit there about as
    /// finely as anywhere, so a value dragged does not voxelize it again on every change.
    pub(super) now: Option<u32>,
    /// How many times the bricks counted a run is thought to take.
    pub(super) unseen: f32,
    /// Whether they are counted again for a run that took clearly fewer.
    pub(super) recounted: bool,
}

impl Forecast {
    /// The resolution to try after the steps took `bricks` on `fitted`, too many.
    fn coarser(&self, fitted: &FittedGrid, bricks: u32) -> u32 {
        let deep = (self.needs.bands.iter().chain([&self.holds]))
            .map(|band| band.deep_cells(&fitted.grid))
            .fold(0.0, f32::max);
        let refit = Coarsened::refit(fitted.resolution, bricks, self.needs.most, deep);
        let kept = |now: &u32| {
            (*now < fitted.resolution) && f64::from(*now) >= KEPT_FROM * f64::from(refit)
        };
        self.now.filter(kept).unwrap_or(refit)
    }
}

/// Room for `bricks` and a little more, as a run gives some that no count at corners sees,
/// and so a value dragged a little further fits too.
pub(super) fn with_slack(bricks: u32) -> u32 {
    bricks.saturating_add(bricks / 4)
}

/// Counting the bricks an entity's steps take.
pub(super) struct ForecastJob;

pub(super) struct Job {
    source: FieldSource,
    forecast: Forecast,
    /// What the resolutions tried so far have found: the one to have it coarsened to.
    coarsened: Option<Coarsened>,
    tries: u32,
    stage: Stage,
}

/// How far a [`Job`]'s count at one resolution has got.
#[derive(Default)]
enum Stage {
    #[default]
    Start,
    Recording(Box<CornersRun>, FittedGrid),
    Sent(CornersCounts, FittedGrid),
}

/// Where an entity's steps fit.
pub(super) struct Fit {
    pub(super) count: Count,
    /// What the mesh is coarsened to, unless it fits as set.
    pub(super) coarsened: Option<Coarsened>,
    /// The band to voxelize the mesh with.
    pub(super) holds: MeshBand,
}

impl RenderJob for ForecastJob {
    type Request = (Read<FieldSource>, Read<Forecast>);
    type Filter = ();
    type Key = RequestId;
    type Job = Job;
    /// Where they fit, or `None` if the bricks could not be counted.
    type Done = Option<Fit>;
    type Param = (
        Option<SRes<GpuVoxelizer>>,
        Option<SRes<SharedSteps>>,
        SRes<RenderQueue>,
    );

    const LABEL: &'static str = "distill forecast";

    fn key((_, forecast): &(&FieldSource, &Forecast)) -> RequestId {
        forecast.request
    }

    fn job((source, forecast): (&FieldSource, &Forecast)) -> Job {
        Job {
            source: source.clone(),
            forecast: forecast.clone(),
            coarsened: None,
            tries: 0,
            stage: Stage::default(),
        }
    }

    fn record(
        job: &mut Job,
        (voxelizer, steps, queue): &mut SystemParamItem<Self::Param>,
        device: &RenderDevice,
        encoder: &mut Encoder,
    ) -> Option<Self::Done> {
        let (Some(voxelizer), Some(steps)) = (voxelizer, steps) else {
            return Some(None);
        };
        let gpu = Gpu {
            device,
            queue,
            voxelizer,
            steps: &steps.0,
        };
        if let Stage::Sent(counts, fitted) = &job.stage {
            let corners = match counts.poll(device)? {
                Ok(counted) => counted.bricks(),
                Err(error) => {
                    warn!("Cannot count the bricks steps would take: {error}");
                    return Some(None);
                }
            };
            let most = job.forecast.needs.most;
            let expected = (f64::from(corners) * f64::from(job.forecast.unseen)).ceil() as u32;
            if expected <= most || job.tries >= MOST_TRIES {
                return Some(Some(Fit {
                    count: Count {
                        resolution: fitted.resolution,
                        corners,
                        expected,
                    },
                    coarsened: job.coarsened,
                    holds: job.forecast.holds,
                }));
            }
            // Depth no step needs goes before detail does.
            if job.forecast.holds != job.forecast.needs.mesh_band {
                job.forecast.holds = job.forecast.needs.mesh_band;
            } else {
                job.coarsened = Some(Coarsened {
                    resolution: job.forecast.coarser(fitted, expected),
                    bricks: expected,
                    most,
                });
            }
            job.stage = Stage::Start;
        }
        let (mut run, fitted) = match std::mem::take(&mut job.stage) {
            Stage::Recording(run, fitted) => (run, fitted),
            _ => {
                job.tries += 1;
                let Some(fitted) = job.fitted(device) else {
                    return Some(None);
                };
                let run = CornersRun::new(job.plan(fitted.grid), device);
                (Box::new(run), fitted)
            }
        };
        job.stage = if run.record(&gpu, encoder, |_, _, _| {}) {
            Stage::Sent(run.counts(encoder), fitted)
        } else {
            Stage::Recording(run, fitted)
        };
        None
    }
}

impl Job {
    /// The grid the mesh would be voxelized on, coarsened as found so far.
    fn fitted(&self, device: &RenderDevice) -> Option<FittedGrid> {
        let Needs {
            room, resolution, ..
        } = &self.forecast.needs;
        let coarsened = (self.coarsened).map_or(*resolution, |coarsened| coarsened.resolution);
        let fits = |grid: &SdfGrid| fits_gpu(Some(device), grid);
        FittedGrid::new(&self.source.bounds(), room, *resolution, coarsened, fits).ok()
    }

    /// The steps run at the corners of `grid`.
    fn plan(&self, grid: SdfGrid) -> CornersPlan {
        let Forecast {
            steps,
            needs,
            holds,
            ..
        } = &self.forecast;
        CornersPlan {
            source: self.source.clone(),
            programs: steps.programs.clone(),
            grid,
            bands: Bands {
                source: holds.on(&grid),
                steps: needs.bands.iter().map(|band| band.on(&grid)).collect(),
            },
            // What they read is known.
            nudge: 0.0,
        }
    }
}
