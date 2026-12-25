//! Keeps each pipeline's [`GridRoom`] in step with where a rough look finds its steps'
//! result reaches and how far it did once run, and voxelizes the mesh again when the room
//! changes. The look also measures how far each step reads, for [`StepReads`]. Steps that
//! have settled before need no look: they go back to what they settled on.

use std::sync::Arc;

use bevy::{prelude::*, render::renderer::RenderDevice};
use distill_core::Aabb;

use super::{
    SdfPipeline,
    reads::StepReads,
    rough::{Found, Look, Looked, RoughLook},
    settled::{SettledSteps, forget_settled},
    status::{PipelineStatus, settle},
    wanted::PipelineAssets,
};
use crate::{
    Coarsened, FACE_NAMES, FieldSource, GridRoom, ScriptSystems, VoxelResolution,
    VoxelizationSystems, VoxelizedSdf,
    render_jobs::JobsDone,
    steps::{StepProgram, StepPrograms},
    voxelization::{expected_interpolation_error, fits_gpu, free_reach, rough_grid},
};

pub(super) struct RoomPlugin;

impl Plugin for RoomPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                forget_settled,
                read_rough_looks,
                read_face_checks,
                size_rooms,
            )
                .chain()
                .after(ScriptSystems)
                // So a mesh is voxelized on the grid its room asks for.
                .before(VoxelizationSystems),
        );
    }
}

/// The longest side of a source's bounds, which room is measured against.
fn longest(source: &FieldSource) -> f32 {
    let bounds = source.bounds();
    (bounds.max - bounds.min).max_element()
}

/// Reads back each check of a result's faces that has arrived, fitting each side's room to
/// the solid it found.
fn read_face_checks(
    device: Option<Res<RenderDevice>>,
    mut rooms: Query<(Entity, &mut GridRoom, &FieldSource, Option<&VoxelizedSdf>)>,
) {
    let Some(device) = device else {
        return;
    };
    for (entity, mut room, source, voxelized) in rooms.iter_mut() {
        // Read once the rough look on its way has set the room it goes on from.
        if room.is_looking() {
            continue;
        }
        let Some((probe, grid)) = room.pending_probe() else {
            continue;
        };
        let grid = *grid;
        // A check of a grid since replaced, or about to be as the room it was fitted to is
        // no longer the room asked for, says nothing of the room the new one needs; the new
        // grid's run is checked in turn.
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

/// Sets each room from the rough look at its steps' result that has arrived, if it is for
/// the steps it now has.
pub(super) fn read_rough_looks(
    mut commands: Commands,
    done: Res<JobsDone<Look>>,
    resolution: Res<VoxelResolution>,
    mut rooms: Query<(
        &mut GridRoom,
        &mut StepReads,
        &FieldSource,
        Option<&Coarsened>,
    )>,
) {
    for (entity, Looked { steps, found }) in done.take() {
        // The entity may have been despawned meanwhile.
        let Ok((mut room, mut reads, source, coarsened)) = rooms.get_mut(entity) else {
            continue;
        };
        // Steps changed since: their own look is on its way.
        if room.steps() != Some(steps) || !room.is_looking() {
            debug!("Dropping a rough look at entity {entity:?}'s steps as they were.");
            continue;
        }
        commands.entity(entity).remove::<RoughLook>();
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
                if let Err(error) = take_look(&mut room, &mut reads, steps, found, &mesh, free) {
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

/// Fits `room` to what a rough look at `steps` found, over a mesh with bounds `mesh` and
/// `free` reach, and takes how far it found each step reads into `reads`. Where
/// the result reaches does not wait on how far the steps read: if that could not be read
/// back, the room is fitted all the same, `reads` keeps what it had, and the error is
/// returned.
fn take_look(
    room: &mut GridRoom,
    reads: &mut StepReads,
    steps: u64,
    found: Found,
    mesh: &Aabb,
    free: f32,
) -> Result<(), String> {
    room.rough(&found.extent, &found.inputs, mesh, free);
    reads.take_look(steps, &found.reads?);
    Ok(())
}

/// Warns of faces the field newly heads below zero just past, as a part lying outside the
/// grid would have it, once each, not on every check while it stays.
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

/// What `size_rooms` reads and writes of each entity.
type Sizing<'a> = (
    Entity,
    &'a SdfPipeline,
    &'a mut StepPrograms,
    &'a mut GridRoom,
    &'a mut StepReads,
    &'a SettledSteps,
    &'a FieldSource,
    Option<&'a VoxelizedSdf>,
    Option<&'a mut PipelineStatus>,
    Option<&'a Coarsened>,
);

/// Fits each room to the mesh and voxelizes the mesh again once the room changes. Whenever
/// the steps change, goes back to what they settled on, if they have before, or else asks
/// for a rough look at their result.
pub(super) fn size_rooms(
    mut commands: Commands,
    device: Option<Res<RenderDevice>>,
    assets: PipelineAssets,
    resolution: Res<VoxelResolution>,
    mut query: Query<Sizing>,
) {
    for (
        entity,
        pipeline,
        mut programs,
        mut room,
        mut reads,
        settled,
        source,
        voxelized,
        status,
        coarsened,
    ) in query.iter_mut()
    {
        // Until every script has loaded, the room it needs is not known.
        let Some(wanted) = assets.wanted(pipeline, &mut programs) else {
            continue;
        };
        let steps = wanted.fingerprint();
        let resolution_now = Coarsened::resolution(coarsened, *resolution);
        let mut resolution_wanted = resolution_now;
        let steps_changed = room.set_steps(steps);
        if steps_changed && let Some(known) = settled.get(steps) {
            debug!("Entity {entity:?}'s steps settled before; going back to what they did on.");
            let mut entity = commands.entity(entity);
            entity.remove::<RoughLook>();
            resolution_wanted = known.fitted.resolution(coarsened, *resolution);
            known.fitted.recall(&mut entity, wanted.keys());
            room.recall(&known.room, resolution_wanted == resolution_now);
            *reads = known.reads.clone();
        } else if steps_changed {
            let programs: Arc<[Arc<StepProgram>]> = wanted.programs().cloned().collect();
            let mesh = source.bounds();
            let grid = rough_grid(&mesh, |grid| fits_gpu(device.as_deref(), grid));
            let nudge = expected_interpolation_error(&mesh, resolution_now);
            match grid.zip(nudge).filter(|_| !programs.is_empty()) {
                Some((grid, nudge)) => {
                    debug!(
                        resolution = ?grid.resolution,
                        nudge,
                        "Taking a rough look at entity {entity:?}'s {} steps.",
                        programs.len()
                    );
                    room.look();
                    commands.entity(entity).insert(RoughLook {
                        steps,
                        grid,
                        programs,
                        nudge,
                    });
                }
                None => {
                    commands.entity(entity).remove::<RoughLook>();
                    if programs.is_empty() {
                        room.mesh_alone();
                    } else {
                        // A mesh with no size to look around.
                        room.look_failed();
                    }
                }
            }
        }
        let free = free_reach(&source.bounds(), resolution_wanted);
        room.fit(longest(source), free);
        let refit = voxelized.filter(|voxelized| {
            Some(voxelized.room) != room.applied() || resolution_wanted != resolution_now
        });
        if let Some(mut status) = status
            && (refit.is_some() || !room.is_settled())
        {
            settle(&mut status, false);
        }
        if let Some(voxelized) = refit {
            info!(
                room = ?room.applied(),
                resolution = resolution_wanted,
                "The room around entity {entity:?}'s mesh, or its resolution, changed; \
                 voxelizing it again."
            );
            voxelized.voxelize_again(&mut commands.entity(entity));
        }
    }
}

#[cfg(test)]
mod tests {
    use distill_gpu::{CornerExtent, Reads};

    use super::*;

    /// A look whose readings could not be read back still fits the room to where the result
    /// reaches, and leaves the readings as they were; one whose readings came back takes
    /// them.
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
            room.set_steps(1);
            room.look();
            reads.set_steps(1, 1);
            let result = take_look(&mut room, &mut reads, 1, found, &mesh, 0.0);
            (room, reads, result)
        };

        let (room, reads, result) = look(Err("lost".into()));
        assert_eq!(result, Err("lost".into()));
        assert!(!room.is_looking());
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

    /// A room no look could be made for is not kept to come back to: the next look may find
    /// a part outside the grid. One fitted to a look, or to the mesh alone, is.
    #[test]
    fn a_room_is_kept_only_once_a_look_has_seen_the_result() {
        let mut room = GridRoom::default();
        room.look();
        room.look_failed();
        assert!(room.settled().is_none());
        room.mesh_alone();
        assert!(room.settled().is_some());
    }
}
