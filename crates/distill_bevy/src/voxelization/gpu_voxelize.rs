//! Voxelizes meshes with distill_gpu inside Bevy's render world. Each mesh gets its own sparse
//! field, which script steps then read. The only thing that comes back to the CPU is the number
//! of its bricks.
//!
//! The mesh is sampled sparsely. First, it is sampled at the corners of all cells. The GPU then
//! counts the cells near the surface, which get bricks, and samples the mesh finely only in
//! those. How near depends on how far the pipeline's first step reads, which the mesh's
//! [`MeshBand`] says.
//!
//! A heavy mesh on a fine grid can still take the GPU seconds. Drivers reset the GPU if a single
//! job takes that long, and nothing else on the desktop is drawn while a job runs. Each part is
//! therefore recorded in slabs over many frames. Each slab is a short submission of its own, and
//! its size depends on how long the one before it took.
//!
//! The grid grows around the mesh by whole cells, so its voxels stay in the same places. If a
//! mesh is voxelized again for more room or a deeper band, it copies the bricks that it had, its
//! [`HeldBricks`], and only samples the rest.
//!
//! An object without a mesh is handled in the same way, but its field has the same value
//! everywhere and is made right away.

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
use distill_core::{BRICK, SdfGrid};
use distill_gpu::{
    BRICK_VOXELS, Band, BlankFields, BrickChoice, ChosenBricks, ReadbackError, SparseSdf,
    Voxelization, Voxelizer, check_sdf_format, shaders::ShaderError,
};

use crate::{
    FieldSource,
    pipeline::Fitting,
    render_jobs::{Encoder, JobsDone, RenderJob, add_render_jobs},
    sdf::{FieldHandle, FieldId, SparseFields},
    slabs::{Slabs, record_slabs},
    voxelization::{
        BrickBudget, Coarsened, GridRoom, MeshBand, Sides, VoxelResolution, VoxelizationSystems,
        VoxelizeTargetMarker, VoxelizedSdf, fits_gpu,
        fitted::FittedGrid,
        voxelized::{HeldBricks, Progress},
    },
};

/// Marks an entity whose SDF has been asked for but not written yet.
#[derive(Component)]
struct AwaitingSdf;

#[derive(Resource)]
pub(crate) struct GpuVoxelizer {
    pub(crate) meshes: Voxelizer,
    /// Makes the field of an object without a mesh.
    pub(crate) blanks: BlankFields,
}

impl GpuVoxelizer {
    fn new(device: &RenderDevice) -> Result<Self, ShaderError> {
        let device = device.wgpu_device();
        Ok(Self {
            meshes: Voxelizer::new(device)?,
            blanks: BlankFields::new(device)?,
        })
    }
}

/// Exists in the main world if the voxelizer could not be built.
#[derive(Resource)]
struct VoxelizerUnavailable;

/// Voxelizes an entity's mesh into the field of its [`VoxelizedSdf`], while the entity is
/// waiting for it.
struct Voxelize;

struct Job {
    source: FieldSource,
    grid: SdfGrid,
    band: Band,
    field: FieldHandle,
    /// The field from which to copy bricks.
    held: Option<FieldHandle>,
    /// The most bricks that the budget allows.
    most_bricks: u32,
    stage: Stage,
}

/// How a [`Job`] ended.
enum Voxelized {
    /// The field is now in [`SparseFields`], and took this many bricks.
    Done(ChosenBricks),
    /// The cells near the surface need more bricks than the budget or the GPU allow.
    TooManyBricks { bricks: u32, most: u32 },
    /// The number of bricks could not be read back from the GPU, so the mesh is not voxelized.
    Failed(ReadbackError),
}

/// The progress of a [`Job`]. Each part of the work that can be heavy is recorded in slabs over
/// many frames.
#[derive(Default)]
enum Stage {
    #[default]
    Start,
    /// Recording the layers of the coarse grid.
    Coarse(Voxelization, Slabs),
    /// The cells have been given bricks. Waiting for the GPU to say how many.
    Counting(Voxelization, BrickChoice),
    /// The bricks have a pool. Copying those that the earlier field already holds.
    Copies(Voxelization, Slabs, ChosenBricks),
    /// Recording the bricks that have to be sampled.
    Bricks(Voxelization, Slabs, ChosenBricks),
}

/// What to do with a [`Job`] after recording a [`Stage`].
enum Recorded {
    /// Continue with this stage in a later frame, because slabs or a count are still on the GPU.
    Later(Stage),
    /// Continue with this stage right away.
    Next(Stage),
    Ended(Voxelized),
}

impl RenderJob for Voxelize {
    type Request = (
        Read<FieldSource>,
        Read<VoxelizedSdf>,
        Option<Read<HeldBricks>>,
    );
    type Filter = With<AwaitingSdf>;
    /// Each field is voxelized once. A new grid comes with a new field.
    type Key = FieldId;
    type Job = Job;
    type Done = Voxelized;
    type Param = (
        Option<SRes<GpuVoxelizer>>,
        SRes<RenderQueue>,
        SResMut<SparseFields>,
    );

    const LABEL: &'static str = "distill voxelize";

    fn key((_, data, _): &(&FieldSource, &VoxelizedSdf, Option<&HeldBricks>)) -> FieldId {
        data.field.id()
    }

    fn job((source, data, held): (&FieldSource, &VoxelizedSdf, Option<&HeldBricks>)) -> Job {
        Job {
            source: source.clone(),
            grid: data.grid,
            band: data.band.on(&data.grid),
            field: data.field.clone(),
            held: held.map(|held| held.field.clone()),
            most_bricks: data.most_bricks,
            stage: Stage::default(),
        }
    }

    fn record(
        job: &mut Job,
        (voxelizer, queue, fields): &mut SystemParamItem<Self::Param>,
        device: &RenderDevice,
        encoder: &mut Encoder,
    ) -> Option<Self::Done> {
        // Without a voxelizer, the main world never asks: see `queue_voxelization`.
        let voxelizer = voxelizer.as_ref()?;
        let (blanks, voxelizer) = (&voxelizer.blanks, &voxelizer.meshes);
        let wgpu_device = device.wgpu_device();
        loop {
            let recorded = match std::mem::take(&mut job.stage) {
                Stage::Start => {
                    let bvh = match &job.source {
                        FieldSource::Mesh(bvh) => bvh,
                        FieldSource::Blank(work_box) => {
                            let distance = work_box.blank_distance();
                            let field =
                                blanks.record(wgpu_device, encoder.get(), &job.grid, distance);
                            fields.insert(&job.field, Arc::new(field));
                            return Some(Voxelized::Done(ChosenBricks::default()));
                        }
                    };
                    let held = job.held.as_ref().and_then(|held| fields.get(held.id()));
                    let voxelization = voxelizer.prepare(
                        wgpu_device,
                        bvh,
                        &job.grid,
                        job.band,
                        held.map(Arc::as_ref),
                    );
                    let (layers, points) = voxelization.coarse_layers();
                    Recorded::Next(Stage::Coarse(voxelization, Slabs::new(layers, points)))
                }
                Stage::Coarse(voxelization, mut slabs) => {
                    let all = record_slabs(&mut slabs, device, queue, encoder, |e, part, t| {
                        let e = e.get();
                        voxelizer.record_coarse(wgpu_device, e, &voxelization, part, t);
                    });
                    Recorded::Later(if all {
                        let count = voxelizer.record_choose(encoder.get(), &voxelization);
                        let start = count.clone();
                        encoder.after_submit(move || start.start());
                        Stage::Counting(voxelization, count)
                    } else {
                        Stage::Coarse(voxelization, slabs)
                    })
                }
                Stage::Counting(voxelization, count) => match count.poll(wgpu_device) {
                    None => Recorded::Later(Stage::Counting(voxelization, count)),
                    // As for every readback, a failure means that the GPU is in trouble.
                    // Starting again would only repeat the work in every frame.
                    Some(Err(error)) => Recorded::Ended(Voxelized::Failed(error)),
                    Some(Ok(chosen)) => job.give_pool(voxelizer, device, voxelization, chosen),
                },
                Stage::Copies(voxelization, mut slabs, chosen) => {
                    let all = record_slabs(&mut slabs, device, queue, encoder, |e, part, t| {
                        let e = e.get();
                        voxelizer.record_copies(wgpu_device, e, &voxelization, part, t);
                    });
                    if all {
                        let slabs = Slabs::new(chosen.fresh, u64::from(BRICK_VOXELS));
                        Recorded::Next(Stage::Bricks(voxelization, slabs, chosen))
                    } else {
                        Recorded::Later(Stage::Copies(voxelization, slabs, chosen))
                    }
                }
                Stage::Bricks(voxelization, mut slabs, chosen) => {
                    let all = record_slabs(&mut slabs, device, queue, encoder, |e, part, t| {
                        let e = e.get();
                        voxelizer.record_bricks(wgpu_device, e, &voxelization, part, t);
                    });
                    if all {
                        fields.insert(&job.field, Arc::new(voxelization.into_field()));
                        Recorded::Ended(Voxelized::Done(chosen))
                    } else {
                        Recorded::Later(Stage::Bricks(voxelization, slabs, chosen))
                    }
                }
            };
            match recorded {
                Recorded::Next(stage) => job.stage = stage,
                Recorded::Later(stage) => {
                    job.stage = stage;
                    return None;
                }
                Recorded::Ended(voxelized) => return Some(voxelized),
            }
        }
    }
}

impl Job {
    /// Makes a pool for the bricks that were `chosen` for `voxelization`, so that they can be
    /// copied and sampled. If there are more than the budget or the GPU allow, this ends the job
    /// instead.
    fn give_pool(
        &self,
        voxelizer: &Voxelizer,
        device: &RenderDevice,
        mut voxelization: Voxelization,
        chosen: ChosenBricks,
    ) -> Recorded {
        let device = device.wgpu_device();
        let bricks = chosen.count();
        let cells = ((self.grid.resolution + BRICK - 1) / BRICK).element_product();
        info!(
            bricks,
            cells,
            "Sampling the mesh finely in {} of {cells} cells, with {} held before.",
            chosen.fresh,
            chosen.held
        );
        let most = self.most_bricks.min(SparseSdf::most_bricks(device));
        let fits = bricks <= most;
        if !fits
            || voxelizer
                .give_pool(device, &mut voxelization, chosen)
                .is_err()
        {
            return Recorded::Ended(Voxelized::TooManyBricks { bricks, most });
        }
        let slabs = Slabs::new(chosen.held, COPIED_BRICK_VOXELS);
        Recorded::Next(Stage::Copies(voxelization, slabs, chosen))
    }
}

/// How many voxels a brick that is copied counts as, for the size of slabs. Copying a brick
/// takes the GPU only a small part of the time that sampling it does.
const COPIED_BRICK_VOXELS: u64 = BRICK_VOXELS as u64 / 64;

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
        match GpuVoxelizer::new(device) {
            Ok(voxelizer) => {
                render_app.insert_resource(voxelizer);
            }
            Err(error) => {
                error!("Cannot build the voxelizer; no mesh will be voxelized: {error}");
                app.insert_resource(VoxelizerUnavailable);
            }
        }
    }
}

/// The components that `queue_voxelization` reads.
type Unvoxelized<'a> = (
    Entity,
    &'a FieldSource,
    Option<&'a GridRoom>,
    Option<&'a Coarsened>,
    Option<&'a MeshBand>,
    Option<&'a HeldBricks>,
    Option<&'a Fitting>,
);

/// Gives each entity with a [`FieldSource`] a grid, and a field for the render world to fill. If
/// the entity has a pipeline, this waits until its grid has been fitted to its steps.
fn queue_voxelization(
    mut commands: Commands,
    meshes: Query<Unvoxelized, (With<VoxelizeTargetMarker>, Without<VoxelizedSdf>)>,
    unavailable: Option<Res<VoxelizerUnavailable>>,
    resolution: Res<VoxelResolution>,
    budget: Res<BrickBudget>,
    device: Option<Res<RenderDevice>>,
) {
    for (entity, source, room, coarsened, band, held, fitting) in meshes.iter() {
        if fitting.is_some_and(|fitting| !fitting.has_fitted()) {
            continue;
        }
        let room = room.and_then(GridRoom::applied).unwrap_or(Sides::ZERO);
        if unavailable.is_some() {
            warn!("Cannot voxelize entity {entity:?}: the voxelizer is unavailable.");
            commands.entity(entity).remove::<VoxelizeTargetMarker>();
            continue;
        }
        let coarsened = Coarsened::resolution(coarsened, *resolution);
        let asked = resolution.0;
        let fits = |grid: &SdfGrid| fits_gpu(device.as_deref(), grid);
        let fitted = match FittedGrid::new(&source.bounds(), &room, asked, coarsened, fits) {
            Ok(fitted) => fitted,
            Err(error) => {
                error!("Cannot voxelize entity {entity:?}: {error}");
                commands.entity(entity).remove::<VoxelizeTargetMarker>();
                continue;
            }
        };
        let FittedGrid {
            grid,
            resolution,
            finest,
        } = fitted;
        if finest < asked {
            info!(
                "Entity {entity:?}'s grid, with the room its steps need, is too large at \
                 resolution {asked}; the finest it can have is {finest}."
            );
        }
        let triangles = match source {
            FieldSource::Mesh(bvh) => bvh.triangles().len(),
            FieldSource::Blank(_) => 0,
        };
        info!(
            triangles,
            resolution = %grid.resolution,
            "Voxelizing entity {entity:?}."
        );
        let blank = matches!(source, FieldSource::Blank(_));
        // If the voxels are not the same, the old field is of no use and only takes up memory.
        if held.is_some_and(|held| grid.cells_from(&held.grid).is_none()) {
            commands.entity(entity).remove::<HeldBricks>();
        }
        commands.entity(entity).insert((
            VoxelizedSdf {
                grid,
                room,
                field: FieldHandle::new(),
                resolution,
                most_bricks: budget.bricks(),
                bricks: ChosenBricks::default(),
                // A blank field has no surface around which to hold values.
                band: band.copied().filter(|_| !blank).unwrap_or_default(),
                blank,
                progress: Progress::Waiting,
            },
            AwaitingSdf,
        ));
    }
}

/// Takes in how the voxelization of each mesh ended. Stores the number of its bricks or, if it
/// took too many, has it voxelized coarser.
fn receive_voxelized(
    mut commands: Commands,
    done: Res<JobsDone<Voxelize>>,
    mut query: Query<&mut VoxelizedSdf>,
) {
    for (entity, field, done) in done.take() {
        // In the meantime, the entity may have been despawned. Its grid may also have been
        // replaced because its steps need other room. The new field is then voxelized by a job
        // of its own.
        let Ok(mut data) = query.get_mut(entity) else {
            continue;
        };
        if data.field.id() != field {
            continue;
        }
        let mut commands = commands.entity(entity);
        commands.remove::<(AwaitingSdf, HeldBricks)>();
        match done {
            Voxelized::Done(bricks) => {
                data.bricks = bricks;
                data.progress = Progress::Done;
                info!("Queued the voxelization of entity {entity:?} on the GPU.");
            }
            Voxelized::TooManyBricks { bricks, most } => data.coarsen(&mut commands, bricks, most),
            Voxelized::Failed(error) => {
                data.progress = Progress::Failed;
                error!(
                    "Cannot voxelize entity {entity:?}'s mesh: its bricks' count did not come \
                     back: {error}"
                );
            }
        }
    }
}
