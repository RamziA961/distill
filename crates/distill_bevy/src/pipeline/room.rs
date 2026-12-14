//! Keeps each pipeline's [`GridRoom`] in step with how far its steps say they reach and
//! how far their result did, and voxelizes the mesh again when the room changes.

use bevy::{prelude::*, render::renderer::RenderDevice};

use super::{
    Pipeline, PipelineStatus, SdfPipeline,
    run::{settle, wanted_steps},
};
use crate::{
    BvhData, Coarsened, GridRoom, ScriptSource, ScriptSystems, Scripts, VoxelResolution,
    VoxelizationSystems, VoxelizedSdf, voxelization::free_reach,
};

pub(super) struct RoomPlugin;

impl Plugin for RoomPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (read_face_checks, size_rooms)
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

/// Reads back each check of a result's faces that has arrived, giving the sides it came
/// close to more room.
fn read_face_checks(
    device: Option<Res<RenderDevice>>,
    mut rooms: Query<(Entity, &mut GridRoom, &BvhData, Option<&VoxelizedSdf>)>,
) {
    let Some(device) = device else {
        return;
    };
    for (entity, mut room, bvh, voxelized) in rooms.iter_mut() {
        let Some((probe, grid)) = room.pending_probe() else {
            continue;
        };
        let grid = *grid;
        // A check of a grid since replaced says nothing of the room the new one needs;
        // the new grid's run is checked in turn.
        if voxelized.is_none_or(|voxelized| voxelized.grid != grid) {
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

/// Sets each room from how far the steps that run say they reach, and voxelizes the mesh
/// again once the room changes.
#[allow(clippy::too_many_arguments)]
fn size_rooms(
    mut commands: Commands,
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
        room.set_steps(wanted.fingerprint());
        let free = free_reach(
            &bvh.0.bounds(),
            Coarsened::resolution(coarsened, *resolution),
        );
        room.set_stated(wanted.reach() as f32, longest(bvh), free);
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
