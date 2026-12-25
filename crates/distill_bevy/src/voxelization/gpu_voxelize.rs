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
//!
//! The grid grows around the mesh in whole cells, its voxels where they were, so a mesh
//! voxelized again for more room or a deeper band copies the bricks it had, its
//! [`HeldBricks`], and samples only the rest.
//!
//! An object with no mesh takes the same way with a field that is the same everywhere, made
//! at once.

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
    BRICK_VOXELS, Band, BlankFields, BrickChoice, ChosenBricks, ReadbackError, ShaderError,
    SparseSdf, Voxelization, Voxelizer, check_sdf_format,
};

use crate::{
    FieldSource,
    render_jobs::{Encoder, JobsDone, RenderJob, add_render_jobs},
    sdf::{FieldHandle, FieldId, SparseFields},
    slabs::{Slabs, record_slabs},
    voxelization::{
        BrickBudget, Coarsened, GridRoom, MeshBand, Sides, VoxelResolution, VoxelizationSystems,
        VoxelizeTargetMarker, VoxelizedSdf, fits_gpu, fitted::FittedGrid, voxelized::HeldBricks,
    },
};

/// Marks an entity whose SDF has been requested but not yet written.
#[derive(Component)]
struct AwaitingSdf;

#[derive(Resource)]
pub(crate) struct GpuVoxelizer {
    pub(crate) meshes: Voxelizer,
    /// What makes the field of an object with no mesh.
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

/// Present in the main world when the voxelizer could not be built.
#[derive(Resource)]
struct VoxelizerUnavailable;

/// Voxelizing an entity's mesh into its [`VoxelizedSdf`]'s field, while it awaits it.
struct Voxelize;

struct Job {
    source: FieldSource,
    grid: SdfGrid,
    band: Band,
    field: FieldHandle,
    /// The field to copy bricks from.
    held: Option<FieldHandle>,
    /// The most bricks the budget allows.
    most_bricks: u32,
    stage: Stage,
}

/// How a [`Job`] ended, for its field.
enum Voxelized {
    /// Its field, now in [`SparseFields`], and how many bricks it took.
    Done {
        field: FieldId,
        bricks: ChosenBricks,
    },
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

impl Voxelized {
    fn field(&self) -> FieldId {
        let (Self::Done { field, .. }
        | Self::TooManyBricks { field, .. }
        | Self::Failed { field, .. }) = *self;
        field
    }
}

/// How far a [`Job`] has got. Each part of the work that can be heavy is recorded in slabs
/// over many frames.
#[derive(Default)]
enum Stage {
    #[default]
    Start,
    /// The coarse grid's layers recorded so far.
    Coarse(Voxelization, Slabs),
    /// The cells given bricks, waiting for the GPU to say how many.
    Counting(Voxelization, BrickChoice),
    /// The bricks given a pool, and those held before copied so far.
    Copies(Voxelization, Slabs, ChosenBricks),
    /// The bricks to sample recorded so far.
    Bricks(Voxelization, Slabs, ChosenBricks),
}

/// Where recording a [`Stage`] leaves its [`Job`].
enum Recorded {
    /// At a stage to go on with in a later frame, as slabs or a count are on the GPU.
    Later(Stage),
    /// At a stage to go on with at once.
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
        // Without a voxelizer the main world never asks; see `queue_voxelization`.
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
                            return Some(Voxelized::Done {
                                field: job.field.id(),
                                bricks: ChosenBricks::default(),
                            });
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
                    // As with every readback, a failure means the GPU is in trouble:
                    // starting again would only repeat the work each frame.
                    Some(Err(error)) => Recorded::Ended(Voxelized::Failed {
                        field: job.field.id(),
                        error,
                    }),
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
                        Recorded::Ended(Voxelized::Done {
                            field: job.field.id(),
                            bricks: chosen,
                        })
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
    /// Gives the bricks `chosen` for `voxelization` a pool, ready to copy and sample, unless
    /// they are more than the budget or the GPU allow.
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
            return Recorded::Ended(Voxelized::TooManyBricks {
                field: self.field.id(),
                bricks,
                most,
            });
        }
        let slabs = Slabs::new(chosen.held, COPIED_BRICK_VOXELS);
        Recorded::Next(Stage::Copies(voxelization, slabs, chosen))
    }
}

/// Voxels a brick to copy counts as in sizing slabs: copying one takes the GPU a small part
/// of what sampling it does.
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

/// What `queue_voxelization` reads of each entity.
type Unvoxelized<'a> = (
    Entity,
    &'a FieldSource,
    Option<&'a GridRoom>,
    Option<&'a Coarsened>,
    Option<&'a MeshBand>,
    Option<&'a HeldBricks>,
);

/// Gives each entity with a [`FieldSource`] a grid and a field for the render world to fill, once the
/// [`GridRoom`] around it is known.
fn queue_voxelization(
    mut commands: Commands,
    meshes: Query<Unvoxelized, (With<VoxelizeTargetMarker>, Without<VoxelizedSdf>)>,
    unavailable: Option<Res<VoxelizerUnavailable>>,
    resolution: Res<VoxelResolution>,
    budget: Res<BrickBudget>,
    device: Option<Res<RenderDevice>>,
) {
    for (entity, source, room, coarsened, band, held) in meshes.iter() {
        let Some(room) = room.map_or(Some(Sides::ZERO), GridRoom::applied) else {
            continue;
        };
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
        // Of no use, and memory held, where the voxels differ.
        if held.is_some_and(|held| grid.cells_from(&held.grid).is_none()) {
            commands.entity(entity).remove::<HeldBricks>();
        }
        commands.entity(entity).insert((
            VoxelizedSdf {
                grid,
                room,
                field: FieldHandle::new(),
                resolution,
                finest,
                most_bricks: budget.bricks(),
                bricks: ChosenBricks::default(),
                // A blank field has no surface to hold values about.
                band: band.copied().filter(|_| !blank).unwrap_or_default(),
                blank,
                voxelized: false,
            },
            AwaitingSdf,
        ));
    }
}

/// Takes how each mesh's voxelization ended: its bricks, or having it voxelized coarser if
/// it took too many.
fn receive_voxelized(
    mut commands: Commands,
    done: Res<JobsDone<Voxelize>>,
    mut query: Query<&mut VoxelizedSdf>,
) {
    for (entity, done) in done.take() {
        // The entity may have been despawned meanwhile, or its grid replaced, as the room
        // its steps need changed; the new field is voxelized by a job of its own.
        let Ok(mut data) = query.get_mut(entity) else {
            continue;
        };
        if data.field.id() != done.field() {
            continue;
        }
        let mut commands = commands.entity(entity);
        commands.remove::<(AwaitingSdf, HeldBricks)>();
        match done {
            Voxelized::Done { bricks, .. } => {
                data.bricks = bricks;
                data.voxelized = true;
                info!("Queued the voxelization of entity {entity:?} on the GPU.");
            }
            Voxelized::TooManyBricks { bricks, most, .. } => {
                let deep = data.band.deep_cells(&data.grid);
                let resolution = Coarsened::refit(data.resolution, bricks, most, deep);
                warn!(
                    bricks,
                    most,
                    "Entity {entity:?}'s mesh takes {bricks} bricks at resolution {}, more \
                     than the {most} allowed; voxelizing it at {resolution} instead.",
                    data.resolution
                );
                commands.remove::<VoxelizedSdf>().insert(Coarsened {
                    resolution,
                    bricks,
                    most,
                });
            }
            Voxelized::Failed { error, .. } => {
                error!(
                    "Cannot voxelize entity {entity:?}'s mesh: its bricks' count did not come \
                     back: {error}"
                );
            }
        }
    }
}
