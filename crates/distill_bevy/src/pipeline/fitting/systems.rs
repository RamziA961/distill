//! The systems in the main world that take a grid through its rounds of fitting. Each asks the
//! render world for the next look or forecast, and takes in what the last one found.

use bevy::{ecs::query::QueryData, prelude::*, render::renderer::RenderDevice};
use distill_core::Aabb;

use super::{Fitted, Fitting, Needs, Stage};
use crate::{
    Coarsened, FACE_NAMES, FieldSource, GridRoom, MeshBand, Sides, VoxelResolution, VoxelizedSdf,
    gpu::jobs::{JobsDone, RequestId},
    pipeline::{
        SdfPipeline,
        bands::{band_to_hold, program_bands},
        forecast::{Forecast, ForecastJob},
        reads::StepReads,
        rough::{Found, Look, RoughLook},
        status::{PipelineStatus, settle},
        wanted::{LastWorking, PipelineAssets, StepSet},
    },
    script::ScriptSystems,
    sdf::SdfData,
    steps::StepPrograms,
    voxelization::{
        BrickLimit, VoxelizationSystems, expected_interpolation_error, fits_gpu, free_reach,
        rough_grid,
    },
};

pub(crate) struct FittingPlugin;

impl Plugin for FittingPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                forget_pipelines,
                take_looks,
                take_forecasts,
                read_face_checks,
                fit_grids,
            )
                .chain()
                .after(ScriptSystems)
                // Run first, so that a mesh is voxelized on the grid that was fitted for it.
                .before(VoxelizationSystems),
        );
    }
}

/// Resets an entity whose [`SdfPipeline`] was removed, as if it had never had one. The mesh is
/// voxelized again with no extra room, at the resolution that is set, and no deeper than its
/// surface needs, unless it already is.
fn forget_pipelines(
    mut commands: Commands,
    mut removed: RemovedComponents<SdfPipeline>,
    query: Query<(Option<&VoxelizedSdf>, Has<Coarsened>), Without<SdfPipeline>>,
) {
    for entity in removed.read() {
        let Ok((voxelized, coarsened)) = query.get(entity) else {
            continue;
        };
        let mut entity = commands.entity(entity);
        entity.remove::<(Fitting, RoughLook, Forecast, GridRoom, StepReads)>();
        entity.remove::<(StepPrograms, LastWorking, MeshBand, Coarsened)>();
        if let Some(voxelized) = voxelized
            && (coarsened || voxelized.room != Sides::ZERO || voxelized.band != MeshBand::default())
        {
            voxelized.voxelize_again(&mut entity);
        }
    }
}

/// The components that `take_looks` reads and writes.
type Looking<'a> = (
    &'a mut Fitting,
    &'a mut GridRoom,
    &'a mut StepReads,
    &'a RoughLook,
    &'a FieldSource,
    Option<&'a Coarsened>,
);

/// Takes in what each rough look found, once it has arrived: the room that the steps need, and
/// how far each step reads.
fn take_looks(
    mut commands: Commands,
    done: Res<JobsDone<Look>>,
    resolution: Res<VoxelResolution>,
    mut query: Query<Looking>,
) {
    for (entity, request, found) in done.take() {
        // In the meantime, the entity may have been despawned, or its pipeline removed.
        let Ok((mut fitting, mut room, mut reads, look, source, coarsened)) = query.get_mut(entity)
        else {
            continue;
        };
        if !matches!(fitting.stage, Stage::Looking(asked) if asked == request) {
            continue;
        }
        commands.entity(entity).remove::<RoughLook>();
        fitting.stage = Stage::Looked(look.steps.clone());
        match found {
            Ok(found) => {
                debug!(
                    extent = ?found.extent,
                    inputs = ?found.inputs,
                    reads = ?found.reads,
                    "A rough look at entity {entity:?}'s result is in."
                );
                let mesh = source.bounds();
                let free = free_reach(&mesh, Coarsened::resolution(coarsened, *resolution));
                if let Err(error) =
                    take_look(&mut room, &mut reads, &look.steps, found, &mesh, free)
                {
                    warn!(
                        "Cannot read back how far entity {entity:?}'s steps read in its rough \
                         look; each run finds it alone: {error}"
                    );
                }
            }
            Err(error) => {
                warn!(
                    "Cannot look roughly at entity {entity:?}'s result; its room and how far \
                     its steps read follow each run alone: {error}"
                );
                room.look_failed();
            }
        }
    }
}

/// Fits `room` to what a rough look at `steps` found, for a mesh with the bounds `mesh` and
/// `free` reach. Also stores in `reads` how far each step reads. The room does not depend on how
/// far the steps read. If that could not be read back, the room is fitted anyway, `reads` stays
/// as it was, and the error is returned.
fn take_look(
    room: &mut GridRoom,
    reads: &mut StepReads,
    steps: &StepSet,
    found: Found,
    mesh: &Aabb,
    free: f32,
) -> Result<(), String> {
    room.rough(&found.extent, &found.inputs, mesh, free);
    reads.take_look(steps.fingerprint, &found.reads?);
    Ok(())
}

/// The components that `take_forecasts` reads and writes.
type Forecasting<'a> = (
    &'a mut Fitting,
    &'a Forecast,
    Option<&'a VoxelizedSdf>,
    Option<&'a Coarsened>,
);

/// Ends the round of each forecast that has arrived. The mesh is voxelized again if its grid,
/// its resolution or its band differs from what was fitted, or if voxelizing it failed.
fn take_forecasts(
    mut commands: Commands,
    done: Res<JobsDone<ForecastJob>>,
    mut query: Query<Forecasting>,
) {
    for (entity, request, fit) in done.take() {
        // In the meantime, the entity may have been despawned, or its pipeline removed.
        let Ok((mut fitting, forecast, voxelized, was)) = query.get_mut(entity) else {
            continue;
        };
        if !matches!(fitting.stage, Stage::Counting(asked) if asked == request) {
            continue;
        }
        let mut entity = commands.entity(entity);
        // The bricks could not be counted. Use the resolution that is set, and let the runs show
        // whether it is too fine.
        let (count, coarsened, holds) = fit.map_or((None, None, forecast.holds), |fit| {
            (Some(fit.count), fit.coarsened, fit.holds)
        });
        entity.remove::<Forecast>().insert(holds);
        if let Some(Coarsened {
            resolution,
            bricks,
            most,
        }) = coarsened
            && was.is_none_or(|was| resolution < was.resolution)
        {
            warn!(
                "Entity {:?}'s steps would take about {bricks} bricks, more than the {most} \
                 allowed; voxelizing it at resolution {resolution} rather than {}.",
                entity.id(),
                forecast.needs.resolution
            );
        }
        match coarsened {
            Some(coarsened) => entity.insert(coarsened),
            None => entity.remove::<Coarsened>(),
        };
        debug!(?count, ?coarsened, needs = ?forecast.needs, "Fitted entity {:?}'s grid.", entity.id());
        let replaced = voxelized.filter(|voxelized| {
            voxelized.has_failed()
                || voxelized.room != forecast.needs.room
                || (voxelized.band != holds && !voxelized.blank)
                || count.map_or(was.is_some(), |count| {
                    count.resolution != voxelized.resolution()
                })
        });
        if let Some(voxelized) = replaced {
            info!(
                room = ?forecast.needs.room,
                band = ?holds,
                resolution = count.map(|count| count.resolution),
                "Voxelizing entity {:?}'s mesh again, as its steps need.",
                entity.id()
            );
            voxelized.voxelize_again(&mut entity);
        }
        let fitted = Fitted {
            needs: forecast.needs.clone(),
            count,
            unseen: forecast.unseen,
            recounted: forecast.recounted,
        };
        fitting.fit(fitted, replaced.is_none());
    }
}

/// The components that `read_face_checks` reads and writes.
type Checking<'a> = (
    Entity,
    &'a mut GridRoom,
    &'a Fitting,
    &'a FieldSource,
    Option<&'a VoxelizedSdf>,
);

/// Reads back each check of a result's faces that has arrived, and fits the room on each side to
/// the solid that it found.
fn read_face_checks(device: Option<Res<RenderDevice>>, mut rooms: Query<Checking>) {
    let Some(device) = device else {
        return;
    };
    for (entity, mut room, fitting, source, voxelized) in rooms.iter_mut() {
        // Only read this once the grid has been fitted to its steps, because it adjusts the room
        // that the fitting gives.
        if !(room.steps()).is_some_and(|steps| fitting.is_fitted_to(steps)) {
            continue;
        }
        let Some((probe, grid)) = room.pending_probe() else {
            continue;
        };
        let grid = *grid;
        // If the check was for a grid that has since been replaced, it says nothing about the
        // room that the new grid needs. The new grid's run is checked in turn.
        if voxelized.is_none_or(|voxelized| {
            voxelized.grid != grid || Some(voxelized.room) != room.applied()
        }) {
            room.drop_probe();
            continue;
        }
        match probe.poll(device.wgpu_device()) {
            None => {}
            Some(Ok(report)) => {
                let before = room.heads_past();
                room.probed(report, &grid, &source.bounds());
                warn_heads_past(entity, before, room.heads_past());
            }
            Some(Err(error)) => {
                error!("Cannot check where entity {entity:?}'s field reaches its grid: {error}");
                room.drop_probe();
            }
        }
    }
}

/// Warns about faces where the field newly heads below zero just past the grid, which suggests
/// that a part lies outside it. Each is warned about once, and not on every check for as long as
/// it stays that way.
fn warn_heads_past(entity: Entity, before: [bool; 6], now: [bool; 6]) {
    let new: Vec<_> = (FACE_NAMES.iter().zip(before.iter().zip(now)))
        .filter(|(_, (before, now))| *now && !**before)
        .map(|(name, _)| *name)
        .collect();
    if !new.is_empty() {
        warn!(
            "Entity {entity:?}'s field heads below zero just past its grid on {}: a part may \
             lie outside the grid and be lost.",
            new.join(", ")
        );
    }
}

/// The components that `fit_grids` reads and writes.
#[derive(QueryData)]
#[query_data(mutable)]
struct ToFit {
    entity: Entity,
    pipeline: &'static SdfPipeline,
    programs: &'static mut StepPrograms,
    last: &'static mut LastWorking,
    fitting: &'static mut Fitting,
    room: &'static mut GridRoom,
    reads: &'static mut StepReads,
    source: Ref<'static, FieldSource>,
    voxelized: Option<&'static VoxelizedSdf>,
    shown: Option<&'static SdfData>,
    status: Option<&'static mut PipelineStatus>,
    coarsened: Option<&'static Coarsened>,
}

/// Moves the fitting of every entity along:
///
/// - Begins a round if its steps have changed.
/// - Continues a round once its look has arrived.
/// - Has bricks counted again if anything else that the grid is fitted to has changed, or if a
///   run showed that the steps on a coarsened mesh take clearly fewer.
/// - Voxelizes the mesh coarser if a run took too many bricks on it.
fn fit_grids(
    mut commands: Commands,
    assets: PipelineAssets,
    resolution: Res<VoxelResolution>,
    limit: BrickLimit,
    mut query: Query<ToFit>,
) {
    let most = limit.most();
    for ToFitItem {
        entity,
        pipeline,
        mut programs,
        mut last,
        mut fitting,
        mut room,
        mut reads,
        source,
        voxelized,
        shown,
        mut status,
        coarsened,
    } in query.iter_mut()
    {
        // What the grid needs is only known once every script has loaded.
        let Some(wanted) = assets.wanted(pipeline, &mut programs, &mut last) else {
            continue;
        };
        let wanted = wanted.step_set();
        room.set_steps(wanted.fingerprint);
        reads.set_steps(wanted.fingerprint, wanted.programs.len());
        let mut entity = commands.entity(entity);
        let mut fitting_on = || {
            if let Some(status) = &mut status {
                settle(status, false);
            }
        };
        if source.is_changed() {
            *fitting = Fitting::default();
            entity.remove::<(RoughLook, Forecast)>();
        }

        let now = Coarsened::resolution(coarsened, *resolution);
        let steps = match std::mem::take(&mut fitting.stage) {
            stage @ (Stage::Looking(_) | Stage::Counting(_)) => {
                fitting.stage = stage;
                fitting_on();
                continue;
            }
            Stage::Looked(steps) => steps,
            // The grid of the last round is not shown yet, and it is not yet known to be
            // unsuitable.
            Stage::Idle if fitting.has_fitted() && !is_shown(voxelized, shown, &fitting, most) => {
                continue;
            }
            Stage::Idle if fitting.is_fitted_to(wanted.fingerprint) => wanted,
            Stage::Idle => {
                fitting_on();
                if let Some(look) = look_at(&wanted, &mut room, &source, now, &limit) {
                    fitting.stage = Stage::Looking(look.request);
                    entity.insert(look);
                    continue;
                }
                wanted
            }
        };

        room.fit(longest(&source), free_reach(&source.bounds(), now));
        let (bands, mesh_band) = program_bands(&steps.programs, &reads.of(steps.programs.len()));
        let needs = Needs {
            steps: steps.fingerprint,
            room: room.applied().unwrap_or(Sides::ZERO),
            mesh_band,
            bands,
            resolution: resolution.0,
            most,
        };
        let fewer = coarsened.is_some()
            && voxelized.is_some_and(|mesh| fitting.takes_clearly_fewer(mesh.field.id()));
        if fewer || (fitting.fitted.as_ref()).is_none_or(|fitted| fitted.needs != needs) {
            fitting_on();
            let request = RequestId::new();
            fitting.stage = Stage::Counting(request);
            entity.insert(Forecast {
                request,
                holds: band_to_hold(voxelized, needs.mesh_band),
                needs,
                now: voxelized.map(VoxelizedSdf::resolution),
                unseen: fitting.unseen(&steps),
                recounted: fewer || fitting.was_recounted(steps.fingerprint),
                steps,
            });
        } else if let Some(voxelized) = voxelized
            && let Some(ran) = fitting.overran(voxelized.field.id(), most)
            // Otherwise, another run is on its way.
            && ran.is_of(&needs)
        {
            fitting_on();
            voxelized.coarsen(&mut entity, ran.bricks, most);
        }
    }
}

/// Whether `voxelized`, the mesh of an entity, is on the grid `shown`, or never will be. The
/// latter is the case if it could not be voxelized, or if a run on it took more than `most`
/// bricks.
fn is_shown(
    voxelized: Option<&VoxelizedSdf>,
    shown: Option<&SdfData>,
    fitting: &Fitting,
    most: u32,
) -> bool {
    voxelized.is_some_and(|voxelized| {
        voxelized.has_failed()
            || (voxelized.is_voxelized()
                && (shown.is_some_and(|shown| shown.grid == voxelized.grid)
                    || fitting.overran(voxelized.field.id(), most).is_some()))
    })
}

/// The longest side of a source's bounds, which room is measured against.
fn longest(source: &FieldSource) -> f32 {
    let bounds = source.bounds();
    (bounds.max - bounds.min).max_element()
}

/// The rough look to take at the result of `steps`, which are new to an entity, on `source`,
/// voxelized at about `resolution`.
///
/// Returns `None` if no look is needed. If no steps run, `room` is fitted to the mesh alone. If
/// there is nothing to look around, the room is left to the runs.
fn look_at(
    steps: &StepSet,
    room: &mut GridRoom,
    source: &FieldSource,
    resolution: u32,
    limit: &BrickLimit,
) -> Option<RoughLook> {
    if steps.programs.is_empty() {
        room.mesh_alone();
        return None;
    }
    let mesh = source.bounds();
    let grid = rough_grid(&mesh, |grid| fits_gpu(limit.device(), grid));
    let nudge = expected_interpolation_error(&mesh, resolution);
    let Some((grid, nudge)) = grid.zip(nudge) else {
        room.look_failed();
        return None;
    };
    debug!(resolution = ?grid.resolution, nudge, "Taking a rough look at {} steps.", steps.programs.len());
    Some(RoughLook {
        request: RequestId::new(),
        steps: steps.clone(),
        grid,
        nudge,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use distill_core::SdfGrid;
    use distill_gpu::{CornerExtent, Reads};

    use super::*;
    use crate::voxelization::Progress;

    /// If a look's readings of how far steps read could not be read back, the room is still
    /// fitted to how far the result reaches, and the readings stay as they were. If they did
    /// come back, they are used.
    #[test]
    fn a_look_fits_the_room_whether_or_not_its_readings_came_back() {
        let mesh = Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0));
        // The result reaches half a unit past the mesh on +x.
        let extent = CornerExtent {
            lowest: [1.0; 6],
            solid: Some(Aabb::new(Vec3::splat(-1.0), Vec3::new(1.5, 1.0, 1.0))),
            near: None,
        };
        let look = |reads_found| {
            let (mut room, mut reads) = (GridRoom::default(), StepReads::default());
            let found = Found {
                extent,
                inputs: Vec::new(),
                reads: reads_found,
            };
            let steps = StepSet {
                fingerprint: 1,
                scripts: 1,
                programs: Arc::new([]),
                numbers: Arc::new([]),
            };
            reads.set_steps(1, 1);
            let result = take_look(&mut room, &mut reads, &steps, found, &mesh, 0.0);
            (room, reads, result)
        };

        let (room, reads, result) = look(Err("lost".into()));
        assert_eq!(result, Err("lost".into()));
        assert_eq!(room.reached().face(1), 0.5);
        assert_eq!(reads.reads(), vec![Reads::default()]);

        let found = Reads {
            inside: 0.25,
            outside: 0.0,
        };
        let (room, reads, result) = look(Ok(vec![found]));
        assert_eq!(result, Ok(()));
        assert_eq!(room.reached().face(1), 0.5);
        assert_eq!(reads.reads(), vec![found]);
    }

    /// The fitting waits for a mesh that is being voxelized. It does not wait for one that could
    /// not be voxelized, so that new steps get another try.
    #[test]
    fn a_mesh_that_failed_to_voxelize_is_not_waited_for() {
        let grid = SdfGrid {
            min: Vec3::ZERO,
            voxel_size: 0.5,
            resolution: UVec3::splat(64),
        };
        let shown = |progress| {
            let voxelized = VoxelizedSdf::at(grid, 512, progress);
            is_shown(Some(&voxelized), None, &Fitting::default(), 1000)
        };
        assert!(!shown(Progress::Waiting));
        assert!(!shown(Progress::Done));
        assert!(shown(Progress::Failed));
    }
}
