//! Voxelizes meshes with distill_gpu inside Bevy's render world, into a sparse field of
//! their own that script steps then read. Nothing here comes back to the CPU but the
//! count of its bricks.
//!
//! The mesh is sampled sparsely: at every cell's corners, then finely only in the cells
//! near its surface, its bricks, which the GPU counts first: as far from it as its
//! [`MeshBand`] says, which its pipeline's first step reads. A heavy mesh on a fine grid
//! can still take the GPU seconds, longer than drivers let one job run before they reset
//! the GPU, and nothing else on the desktop is drawn while a job runs. So each part is
//! recorded in slabs over many frames, each a short submission of its own, sized from how
//! long the one before took.

use std::sync::Arc;

use bevy::{
    ecs::system::{
        SystemParamItem,
        lifetimeless::{Read, SRes, SResMut},
    },
    prelude::*,
    render::{
        RenderApp,
        renderer::{RenderAdapter, RenderDevice, RenderQueue},
    },
};
use distill_core::{BRICK, Bvh, SdfGrid};
use distill_gpu::{
    BRICK_VOXELS, Band, BrickCount, ReadbackError, SparseSdf, Voxelization, Voxelizer,
    check_sdf_format,
};

use crate::{
    bvh::BvhData,
    render_jobs::{Encoder, JobsDone, RenderJob, add_render_jobs},
    sdf::{FieldHandle, FieldId, SparseFields},
    slabs::{Slabs, record_slabs},
    voxelization::{
        BrickBudget, Coarsened, GridRoom, Sides, VoxelResolution, VoxelizationSystems,
        VoxelizeTargetMarker, fits_gpu,
    },
};

/// Voxels between the room left around the mesh and the grid's faces, along the longest
/// axis, so a surface at the edge of that room stays inside the grid.
pub(crate) const EDGE_MARGIN: u32 = 4;

/// An entity's mesh, voxelized: the grid it covers, in the mesh's space, and its field.
/// Script steps read it to write the entity's [`crate::SdfData`].
#[derive(Component, Debug)]
pub struct VoxelizedSdf {
    pub grid: SdfGrid,
    /// The room left around the mesh's bounds, which the grid was fitted to.
    pub(crate) room: Sides,
    /// The resolution the grid was fitted with, and the most bricks it may take.
    resolution: u32,
    most_bricks: u32,
    /// The bricks it took, once voxelized.
    pub(crate) bricks: u32,
    /// How far from its surface its field holds values in bricks, in model units: the
    /// entity's [`MeshBand`] as it was voxelized.
    pub(crate) band: MeshBand,
    pub(crate) field: FieldHandle,
    /// Whether the field has been submitted to the GPU.
    voxelized: bool,
}

impl VoxelizedSdf {
    /// How far from its surface its field holds values in bricks, past the band every field
    /// holds, in model units: as far as the pipeline's first step reads it.
    pub fn band(&self) -> MeshBand {
        self.band
    }

    pub fn is_voxelized(&self) -> bool {
        self.voxelized
    }

    /// The resolution its grid was fitted with.
    pub(crate) fn resolution(&self) -> u32 {
        self.resolution
    }
}

/// How much further from its surface than the band every field holds an entity's voxelized
/// mesh holds its values in bricks, in model units, inside and outside: as far as its
/// pipeline's first step reads it. Its pipeline sets it before the mesh is first voxelized,
/// and voxelizes the mesh again when it changes.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshBand {
    pub inside: f32,
    pub outside: f32,
}

impl MeshBand {
    /// How many cells deeper than the surface's its band is on `grid`, inside and outside
    /// together.
    pub(crate) fn deep_cells(self, grid: &SdfGrid) -> f32 {
        (self.inside.max(0.0) + self.outside.max(0.0)) / grid.voxel_size / BRICK as f32
    }

    /// Its band on `grid`, in voxels: the surface's, and as far again as it says.
    pub(crate) fn on(self, grid: &SdfGrid) -> Band {
        let voxels = |units: f32| units.max(0.0) / grid.voxel_size;
        Band {
            inside: Band::SURFACE.inside + voxels(self.inside),
            outside: Band::SURFACE.outside + voxels(self.outside),
        }
    }
}

/// Marks an entity whose SDF has been requested but not yet written.
#[derive(Component)]
struct AwaitingSdf;

#[derive(Resource)]
pub(crate) struct GpuVoxelizer(pub(crate) Voxelizer);

/// Present in the main world when the voxelizer could not be built.
#[derive(Resource)]
struct VoxelizerUnavailable;

/// Voxelizing an entity's mesh into its [`VoxelizedSdf`]'s field, while it awaits it.
struct Voxelize;

struct Job {
    bvh: Bvh,
    grid: SdfGrid,
    band: Band,
    field: FieldHandle,
    /// The most bricks the budget allows.
    most_bricks: u32,
    stage: Stage,
}

/// How a [`Job`] ended, for its field.
enum Voxelized {
    /// Its field, now in [`SparseFields`], and how many bricks it took.
    Done { field: FieldId, bricks: u32 },
    /// Its cells near the surface took more bricks than the budget or the GPU allow.
    TooManyBricks {
        field: FieldId,
        bricks: u32,
        most: u32,
    },
    /// The GPU's count of its bricks could not be read back; it is not voxelized.
    Failed {
        field: FieldId,
        error: ReadbackError,
    },
}

/// How far a [`Job`] has got. Each part of the work that can be heavy is recorded in slabs
/// over many frames.
enum Stage {
    /// Not begun.
    Start,
    /// The coarse grid's layers recorded so far.
    Coarse(Voxelization, Slabs),
    /// The cells given bricks, waiting for the GPU to say how many.
    Counting(Voxelization, BrickCount),
    /// The bricks given a pool, and those recorded so far.
    Bricks(Voxelization, Slabs),
}

impl RenderJob for Voxelize {
    type Request = (Read<BvhData>, Read<VoxelizedSdf>);
    type Filter = With<AwaitingSdf>;
    /// Each field is voxelized once: a new grid comes with a new field.
    type Key = FieldId;
    type Job = Job;
    /// The field voxelized, which may since have been replaced by one on another grid, or
    /// why it could not be.
    type Done = Voxelized;
    type Param = (
        Option<SRes<GpuVoxelizer>>,
        SRes<RenderQueue>,
        SResMut<SparseFields>,
    );

    const LABEL: &'static str = "distill voxelize";

    fn key((_, data): &(&BvhData, &VoxelizedSdf)) -> FieldId {
        data.field.id()
    }

    fn job((BvhData(bvh), data): (&BvhData, &VoxelizedSdf)) -> Job {
        Job {
            bvh: bvh.clone(),
            grid: data.grid,
            band: data.band.on(&data.grid),
            field: data.field.clone(),
            most_bricks: data.most_bricks,
            stage: Stage::Start,
        }
    }

    fn record(
        job: &mut Job,
        (voxelizer, queue, fields): &mut SystemParamItem<Self::Param>,
        device: &RenderDevice,
        encoder: &mut Encoder,
    ) -> Option<Self::Done> {
        // Without a voxelizer the main world never asks; see `queue_voxelization`.
        let voxelizer = &voxelizer.as_ref()?.0;
        let wgpu_device = device.wgpu_device();
        loop {
            match std::mem::replace(&mut job.stage, Stage::Start) {
                Stage::Start => {
                    let voxelization =
                        voxelizer.prepare(wgpu_device, &job.bvh, &job.grid, job.band);
                    let (layers, points) = voxelization.coarse_layers();
                    job.stage = Stage::Coarse(voxelization, Slabs::new(layers, points));
                }
                Stage::Coarse(voxelization, mut slabs) => {
                    let recorded =
                        record_slabs(&mut slabs, device, queue, encoder, |e, part, t| {
                            voxelizer.record_coarse(wgpu_device, e, &voxelization, part, t);
                        });
                    if !recorded {
                        job.stage = Stage::Coarse(voxelization, slabs);
                        return None;
                    }
                    let count = voxelizer.record_choose(encoder.get(), &voxelization);
                    let start = count.clone();
                    encoder.after_submit(move || start.start());
                    job.stage = Stage::Counting(voxelization, count);
                    return None;
                }
                Stage::Counting(mut voxelization, count) => match count.poll(wgpu_device) {
                    None => {
                        job.stage = Stage::Counting(voxelization, count);
                        return None;
                    }
                    Some(Err(error)) => {
                        // As with every readback, a failure means the GPU is in trouble:
                        // starting again would only repeat the work each frame.
                        return Some(Voxelized::Failed {
                            field: job.field.id(),
                            error,
                        });
                    }
                    Some(Ok(bricks)) => {
                        let cells = ((job.grid.resolution + BRICK - 1) / BRICK).element_product();
                        info!(
                            bricks,
                            cells, "Sampling the mesh finely in {bricks} of {cells} cells."
                        );
                        let most = job.most_bricks.min(SparseSdf::most_bricks(wgpu_device));
                        if bricks > most
                            || voxelizer
                                .give_pool(wgpu_device, &mut voxelization, bricks)
                                .is_err()
                        {
                            return Some(Voxelized::TooManyBricks {
                                field: job.field.id(),
                                bricks,
                                most,
                            });
                        }
                        let slabs = Slabs::new(bricks, u64::from(BRICK_VOXELS));
                        job.stage = Stage::Bricks(voxelization, slabs);
                    }
                },
                Stage::Bricks(voxelization, mut slabs) => {
                    let recorded =
                        record_slabs(&mut slabs, device, queue, encoder, |e, part, t| {
                            voxelizer.record_bricks(wgpu_device, e, &voxelization, part, t);
                        });
                    if !recorded {
                        job.stage = Stage::Bricks(voxelization, slabs);
                        return None;
                    }
                    // The bricks' slabs were one item a brick.
                    fields.insert(&job.field, Arc::new(voxelization.into_field()));
                    return Some(Voxelized::Done {
                        field: job.field.id(),
                        bricks: slabs.items,
                    });
                }
            }
        }
    }
}

pub struct GpuVoxelizePlugin;

impl Plugin for GpuVoxelizePlugin {
    fn build(&self, app: &mut App) {
        add_render_jobs::<Voxelize>(app);
        app.add_systems(
            Update,
            (queue_voxelization, receive_voxelized).in_set(VoxelizationSystems),
        );
    }

    fn finish(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            app.insert_resource(VoxelizerUnavailable);
            return;
        };
        render_app.init_resource::<SparseFields>();
        let device = render_app.world().resource::<RenderDevice>();
        let adapter = render_app.world().resource::<RenderAdapter>();
        if let Err(error) = check_sdf_format(adapter, device.wgpu_device()) {
            error!("Cannot hold SDFs on this GPU; no mesh will be voxelized: {error}");
            app.insert_resource(VoxelizerUnavailable);
            return;
        }
        match Voxelizer::new(device.wgpu_device()) {
            Ok(voxelizer) => {
                render_app.insert_resource(GpuVoxelizer(voxelizer));
            }
            Err(error) => {
                error!("Cannot build the voxelizer; no mesh will be voxelized: {error}");
                app.insert_resource(VoxelizerUnavailable);
            }
        }
    }
}

/// Gives each mesh with a BVH a grid and a field for the render world to fill.
/// The grid is fitted to the mesh's bounds and the [`GridRoom`] around them, once that is
/// known; without one, to the bounds alone.
#[allow(clippy::type_complexity)]
fn queue_voxelization(
    mut commands: Commands,
    meshes: Query<
        (
            Entity,
            &BvhData,
            Option<&GridRoom>,
            Option<&Coarsened>,
            Option<&MeshBand>,
        ),
        (With<VoxelizeTargetMarker>, Without<VoxelizedSdf>),
    >,
    unavailable: Option<Res<VoxelizerUnavailable>>,
    resolution: Res<VoxelResolution>,
    budget: Res<BrickBudget>,
    device: Option<Res<RenderDevice>>,
) {
    for (entity, BvhData(bvh), room, coarsened, band) in meshes.iter() {
        let resolution = Coarsened::resolution(coarsened, *resolution);
        let room = match room {
            None => Sides::ZERO,
            Some(room) => match room.applied() {
                Some(room) => room,
                None => continue,
            },
        };
        if unavailable.is_some() {
            warn!("Cannot voxelize entity {entity:?}: the voxelizer is unavailable.");
            commands.entity(entity).remove::<VoxelizeTargetMarker>();
            continue;
        }

        let bounds = room.around(&bvh.bounds());
        let mut fitted = SdfGrid::fit(&bounds, resolution, EDGE_MARGIN);
        // Finer than the GPU's buffers hold the field at: as fine as they do.
        let fits = |grid: &SdfGrid| fits_gpu(device.as_deref(), grid);
        let mut most = resolution;
        while let Ok(grid) = &fitted
            && !fits(grid)
        {
            most = most * 15 / 16;
            fitted = SdfGrid::fit(&bounds, most, EDGE_MARGIN);
        }
        if most < resolution {
            warn!(
                "Entity {entity:?}'s field is too fine at resolution {resolution} for this \
                 GPU's buffers; voxelizing it at {most}."
            );
        }
        let grid = match fitted {
            Ok(grid) => grid,
            Err(error) => {
                error!("Cannot voxelize entity {entity:?}: {error}");
                commands.entity(entity).remove::<VoxelizeTargetMarker>();
                continue;
            }
        };

        info!(
            triangles = bvh.triangles().len(),
            resolution = %grid.resolution,
            "Voxelizing entity {entity:?}."
        );
        commands.entity(entity).insert((
            VoxelizedSdf {
                grid,
                room,
                field: FieldHandle::new(),
                resolution,
                most_bricks: budget.bricks(),
                bricks: 0,
                band: band.copied().unwrap_or_default(),
                voxelized: false,
            },
            AwaitingSdf,
        ));
    }
}

fn receive_voxelized(
    mut commands: Commands,
    done: Res<JobsDone<Voxelize>>,
    mut query: Query<&mut VoxelizedSdf>,
) {
    for (entity, done) in done.take() {
        let (Voxelized::Done { field, .. }
        | Voxelized::TooManyBricks { field, .. }
        | Voxelized::Failed { field, .. }) = done;
        // The entity may have been despawned meanwhile, or its grid replaced, as the room
        // its steps need changed; the new field is voxelized by a job of its own.
        let Ok(mut data) = query.get_mut(entity) else {
            continue;
        };
        if data.field.id() != field {
            continue;
        }
        if let Voxelized::Failed { error, .. } = &done {
            error!(
                "Cannot voxelize entity {entity:?}'s mesh: its bricks' count did not come \
                 back: {error}"
            );
            commands.entity(entity).remove::<AwaitingSdf>();
            continue;
        }
        if let Voxelized::TooManyBricks { bricks, most, .. } = done {
            let deep = data.band.deep_cells(&data.grid);
            let resolution = Coarsened::refit(data.resolution, bricks, most, deep);
            warn!(
                bricks,
                most,
                "Entity {entity:?}'s mesh takes {bricks} bricks at resolution {}, more than \
                 the {most} allowed; voxelizing it at {resolution} instead.",
                data.resolution
            );
            commands
                .entity(entity)
                .remove::<(AwaitingSdf, VoxelizedSdf)>()
                .insert(Coarsened {
                    resolution,
                    bricks,
                    most,
                });
            continue;
        }
        if let Voxelized::Done { bricks, .. } = done {
            data.bricks = bricks;
        }
        data.voxelized = true;
        commands.entity(entity).remove::<AwaitingSdf>();
        info!("Queued the voxelization of entity {entity:?} on the GPU.");
    }
}
