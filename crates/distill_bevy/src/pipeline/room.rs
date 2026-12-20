//! Keeps each pipeline's [`GridRoom`] in step with where a rough look finds its steps'
//! result reaches and how far it did once run, and voxelizes the mesh again when the room
//! changes. The look also measures how far each step reads, for [`StepReads`].

use bevy::{prelude::*, render::renderer::RenderDevice};

use super::{
    Pipeline, PipelineStatus, SdfPipeline,
    reads::StepReads,
    rough::{Look, Looked, RoughLook},
    run::{settle, wanted_steps},
};
use crate::{
    BvhData, Coarsened, GridRoom, ScriptSource, ScriptSystems, Scripts, VoxelResolution,
    VoxelizationSystems, VoxelizedSdf,
    render_jobs::JobsDone,
    voxelization::{expected_interpolation_error, fits_gpu, free_reach, rough_grid},
};

pub(super) struct RoomPlugin;

impl Plugin for RoomPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (read_rough_looks, read_face_checks, size_rooms)
                .chain()
                .after(ScriptSystems)
                // So a mesh is voxelized on the grid its room asks for.
                .before(VoxelizationSystems),
        );
    }
}

/// The longest side of a mesh's bounds, which room is measured against.
fn longest(BvhData(bvh): &BvhData) -> f32 {
    let bounds = bvh.bounds();
    (bounds.max - bounds.min).max_element()
}

/// Reads back each check of a result's faces that has arrived, fitting each side's room to
/// the solid it found.
fn read_face_checks(
    device: Option<Res<RenderDevice>>,
    mut rooms: Query<(Entity, &mut GridRoom, &BvhData, Option<&VoxelizedSdf>)>,
) {
    let Some(device) = device else {
        return;
    };
    for (entity, mut room, bvh, voxelized) in rooms.iter_mut() {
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
                room.probed(report, &grid, &bvh.0.bounds());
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
    mut rooms: Query<(&mut GridRoom, &mut StepReads, &BvhData, Option<&Coarsened>)>,
) {
    for (entity, Looked { steps, found }) in done.take() {
        // The entity may have been despawned meanwhile.
        let Ok((mut room, mut reads, bvh, coarsened)) = rooms.get_mut(entity) else {
            continue;
        };
        // Steps changed since: their own look is on its way.
        if room.steps() != Some(steps) || !room.is_looking() {
            debug!("Dropping a rough look at entity {entity:?}'s steps as they were.");
            continue;
        }
        commands.entity(entity).remove::<RoughLook>();
        match found {
            Ok((extent, found)) => {
                debug!(
                    ?extent,
                    ?found,
                    "A rough look at entity {entity:?}'s result is in."
                );
                let mesh = bvh.0.bounds();
                let free = free_reach(&mesh, Coarsened::resolution(coarsened, *resolution));
                room.rough(&extent, &mesh, free);
                reads.take_look(steps, &found);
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

/// Warns of faces the field newly heads below zero just past, as a part lying outside the
/// grid would have it, once each, not on every check while it stays.
fn warn_heads_past(entity: Entity, before: [bool; 6], now: [bool; 6]) {
    let names = ["-x", "+x", "-y", "+y", "-z", "+z"];
    let new: Vec<_> = (names.iter().zip(before.iter().zip(now)))
        .filter(|(_, (before, now))| *now && !**before)
        .map(|(name, _)| *name)
        .collect();
    if !new.is_empty() {
        warn!(
            "Entity {entity:?}'s field heads below zero just past its grid on {}: a part may \
             lie outside the grid and be lost. Give the step that moves it there a reach.",
            new.join(", ")
        );
    }
}

/// What `size_rooms` reads and writes of each entity.
type Sizing<'a> = (
    Entity,
    &'a SdfPipeline,
    &'a mut GridRoom,
    &'a BvhData,
    Option<&'a VoxelizedSdf>,
    Option<&'a mut PipelineStatus>,
    Option<&'a Coarsened>,
);

/// Fits each room to the mesh, asks for a rough look at the steps' result whenever they
/// change, and voxelizes the mesh again once the room changes.
#[allow(clippy::too_many_arguments)]
fn size_rooms(
    mut commands: Commands,
    device: Option<Res<RenderDevice>>,
    pipelines: Res<Assets<Pipeline>>,
    scripts: Res<Scripts>,
    sources: Res<Assets<ScriptSource>>,
    asset_server: Res<AssetServer>,
    resolution: Res<VoxelResolution>,
    mut query: Query<Sizing>,
) {
    for (entity, pipeline, mut room, bvh, voxelized, status, coarsened) in query.iter_mut() {
        // Until every script has loaded, the room it needs is not known.
        let Some(wanted) = wanted_steps(
            Some(pipeline),
            &pipelines,
            &scripts,
            &sources,
            &asset_server,
        ) else {
            continue;
        };
        let steps = wanted.fingerprint();
        if room.set_steps(steps) {
            let scripts = wanted.scripts();
            let mesh = bvh.0.bounds();
            let grid = rough_grid(&mesh, |grid| fits_gpu(device.as_deref(), grid));
            let nudge =
                expected_interpolation_error(&mesh, Coarsened::resolution(coarsened, *resolution));
            match grid.zip(nudge).filter(|_| !scripts.is_empty()) {
                Some((grid, nudge)) => {
                    debug!(
                        resolution = ?grid.resolution,
                        nudge,
                        "Taking a rough look at entity {entity:?}'s {} steps.",
                        scripts.len()
                    );
                    room.look();
                    commands.entity(entity).insert(RoughLook {
                        steps,
                        grid,
                        scripts: scripts.into(),
                        nudge,
                    });
                }
                None => {
                    commands.entity(entity).remove::<RoughLook>();
                    if scripts.is_empty() {
                        room.mesh_alone();
                    } else {
                        // A mesh with no size to look around.
                        room.look_failed();
                    }
                }
            }
        }
        let free = free_reach(
            &bvh.0.bounds(),
            Coarsened::resolution(coarsened, *resolution),
        );
        room.fit(longest(bvh), free);
        let refit = voxelized.is_some_and(|voxelized| Some(voxelized.room) != room.applied());
        if let Some(mut status) = status
            && (refit || !room.is_settled())
        {
            settle(&mut status, false);
        }
        if refit {
            info!(
                room = ?room.applied(),
                "The room around entity {entity:?}'s mesh changed; voxelizing it again."
            );
            commands.entity(entity).remove::<VoxelizedSdf>();
        }
    }
}
