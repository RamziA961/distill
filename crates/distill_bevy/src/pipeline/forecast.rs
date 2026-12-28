//! Counts how many bricks a run of an entity's steps would take, in the render world. The steps
//! run only at the corners of the cells, on the same grid that the run would use, as a run
//! decides by the corners which cells get bricks. The mesh can then be voxelized right away at a
//! resolution where its steps fit, instead of running them first to find out that they do not.
//!
//! A run also gives out bricks that the corners do not show, for detail finer than a cell. These
//! are not counted, so each run is still checked, and if it takes too many bricks, the mesh is
//! voxelized again.

use std::sync::Arc;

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
    gpu::{
        jobs::{Encoder, RenderJob, RequestId, add_render_jobs},
        on_demand::OnDemand,
    },
    steps::GpuSteps,
    voxelization::{FittedGrid, GpuVoxelizer, fits_gpu},
};

/// The largest number of resolutions to try. Each is chosen using the count before it, so the
/// second one usually fits.
const MOST_TRIES: u32 = 6;

/// The mesh keeps its resolution if that is at least this fraction of the resolution that the
/// steps' bricks ask for.
const KEPT_FROM: f64 = 0.9;

pub(super) struct ForecastPlugin;

impl Plugin for ForecastPlugin {
    fn build(&self, app: &mut App) {
        add_render_jobs::<ForecastJob>(app);
    }
}

/// Asks for a forecast of how many bricks an entity's steps take. Stays on the entity until the
/// forecast has arrived.
#[derive(Component, Clone)]
pub(super) struct Forecast {
    pub(super) request: RequestId,
    pub(super) steps: StepSet,
    /// What to fit the grid to.
    pub(super) needs: Needs,
    /// The band to voxelize the mesh with. It is at least as deep as the first step needs. It
    /// may be deeper, as it already is now, but only if that fits.
    pub(super) holds: MeshBand,
    /// The resolution that the mesh is voxelized at now. It is kept if the steps fit there and
    /// it is about as fine as possible, so that dragging a value does not voxelize the mesh
    /// again on every change.
    pub(super) now: Option<u32>,
    /// How many times the counted bricks a run is expected to take.
    pub(super) unseen: f32,
    /// Whether this is a recount, made because a run took clearly fewer bricks.
    pub(super) recounted: bool,
}

impl Forecast {
    /// The resolution to try next, after the steps took `bricks` on `fitted`, which was too
    /// many.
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

/// Room for `bricks` and a few more. A run gives out some bricks that no count at the corners
/// sees, and this also leaves room for a value that is dragged a little further.
pub(super) fn with_slack(bricks: u32) -> u32 {
    bricks.saturating_add(bricks / 4)
}

/// Counts the bricks that an entity's steps take.
pub(super) struct ForecastJob;

pub(super) struct Job {
    source: FieldSource,
    forecast: Forecast,
    /// The coarser resolution found so far, by the resolutions already tried.
    coarsened: Option<Coarsened>,
    tries: u32,
    stage: Stage,
}

/// The progress of a [`Job`]'s count at one resolution.
#[derive(Default)]
enum Stage {
    #[default]
    Start,
    Recording(Box<CornersRun>, FittedGrid),
    Sent(CornersCounts, FittedGrid),
}

/// The grid that an entity's steps fit on.
pub(super) struct Fit {
    pub(super) count: Count,
    /// What the mesh is coarsened to, or `None` if it fits at the resolution that is set.
    pub(super) coarsened: Option<Coarsened>,
    /// The band to voxelize the mesh with.
    pub(super) holds: MeshBand,
}

impl RenderJob for ForecastJob {
    type Request = (Read<FieldSource>, Read<Forecast>);
    type Filter = ();
    type Key = RequestId;
    type Job = Job;
    /// The grid where the steps fit, or `None` if the bricks could not be counted.
    type Done = Option<Fit>;
    type Param = (
        SRes<OnDemand<GpuVoxelizer>>,
        SRes<OnDemand<Arc<GpuSteps>>>,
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
        let (voxelizer, steps) = (
            voxelizer.get_or_compile(encoder.compiler()),
            steps.get_or_compile(encoder.compiler()),
        );
        let gpu = Gpu {
            device,
            queue,
            voxelizer: voxelizer?,
            steps: steps?,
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
            // Give up depth that no step needs before giving up detail.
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
    /// The grid that the mesh would be voxelized on, with the coarsening found so far.
    fn fitted(&self, device: &RenderDevice) -> Option<FittedGrid> {
        let Needs {
            room, resolution, ..
        } = &self.forecast.needs;
        let coarsened = (self.coarsened).map_or(*resolution, |coarsened| coarsened.resolution);
        let fits = |grid: &SdfGrid| fits_gpu(Some(device), grid);
        FittedGrid::new(&self.source.bounds(), room, *resolution, coarsened, fits).ok()
    }

    /// The steps, to run at the corners of `grid`.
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
            // How far they read is already known.
            nudge: 0.0,
        }
    }
}
