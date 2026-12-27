//! Turns a mesh into an SDF on the GPU.

use std::{ops::Range, sync::Arc};

use bytemuck::{Pod, Zeroable};
use distill_core::{Bvh, SdfGrid};
use wgpu::BindingResource::TextureView;

use crate::{
    Band, PassTimer, ReadbackError,
    readback::WordProbe,
    shaders::{self, ShaderError},
    sparse::{self, SparseSdf, TooManyBricks},
    wgpu_helpers::{
        buffer, buffer_group, dispatch_over, filled_buffer, group, group_layout, pipeline,
        pipeline_layout, read, read_pool, read_write, readback_buffer, shader, uniform,
        uniform_buffer, workgroups, write_pool,
    },
};

/// Must match `@workgroup_size` of the passes over cells and corners in `voxelize.wesl`.
const WORKGROUP_SIZE: u32 = 4;

/// The size of `Sorted` in `voxelize.wesl`, which has two words.
const SORTED_BYTES: u64 = 8;

/// Samples the signed distance to a mesh into a [`SparseSdf`]: see `voxelize.wesl`.
pub struct Voxelizer {
    coarse: wgpu::ComputePipeline,
    choose: wgpu::ComputePipeline,
    count_bricks: wgpu::ComputePipeline,
    bricks: wgpu::ComputePipeline,
    copy: wgpu::ComputePipeline,
    mesh_layout: wgpu::BindGroupLayout,
    corners_layout: wgpu::BindGroupLayout,
    grid_layout: wgpu::BindGroupLayout,
    cells_layout: wgpu::BindGroupLayout,
    brick_cells_layout: wgpu::BindGroupLayout,
    part_layout: wgpu::BindGroupLayout,
    bricks_layout: wgpu::BindGroupLayout,
    held_layout: wgpu::BindGroupLayout,
    copy_layout: wgpu::BindGroupLayout,
}

/// A mesh that is ready to be voxelized into its own field. The work can be split into parts and
/// spread over frames:
///
/// 1. Sample the layers of the coarse grid.
/// 2. Give bricks to the cells near the surface, count them, and create a pool for them.
/// 3. Fill the bricks. If the mesh was voxelized before, the bricks that the earlier field
///    already holds are copied, and the others are sampled.
pub struct Voxelization {
    field: SparseSdf,
    mesh: wgpu::BindGroup,
    /// The grid, the coarse grid, and which corners fix the sign, for `sample_coarse` and
    /// `choose`. For `sample_bricks`, only the grid.
    corners: wgpu::BindGroup,
    grid: wgpu::BindGroup,
    /// The table, the cells of the bricks and their count, for `choose`. For `sample_bricks`,
    /// only the cells of the bricks.
    cells: wgpu::BindGroup,
    brick_cells: wgpu::BindGroup,
    /// How many bricks were given out, while it is read back.
    count: Arc<WordProbe>,
    /// How many bricks to sample and how many to copy: `Sorted` in `voxelize.wesl`.
    sorted: wgpu::Buffer,
    /// The field from an earlier voxelization, for `choose`.
    held: wgpu::BindGroup,
    /// What `copy_bricks` reads from that field, if there is one.
    copied: Option<Copied>,
    /// The chosen bricks, once there is a pool for them.
    bricks: Option<ChosenBricks>,
}

/// What is read from the field that bricks are copied from: `Held` in `voxelize.wesl`, its table
/// and its pool.
struct Copied {
    held: wgpu::Buffer,
    table: wgpu::Buffer,
    pool: wgpu::TextureView,
}

impl Copied {
    /// Prepares to copy bricks of `held` into a field on `grid`. Returns `None` if the voxels of
    /// the two grids do not lie in the same places.
    fn new(device: &wgpu::Device, grid: &SdfGrid, held: &SparseSdf) -> Option<Self> {
        let offset = grid.cells_from(held.grid())?;
        let uniform = GpuHeld {
            offset: offset.to_array(),
            exists: 1,
            resolution: held.grid().resolution.to_array(),
            _pad: 0,
        };
        Some(Self {
            held: uniform_buffer(device, "distill held bricks", &uniform),
            table: held.table().clone(),
            pool: held.pool_view().clone(),
        })
    }
}

/// How many bricks the mesh's cells were given: see [`Voxelizer::record_choose`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChosenBricks {
    /// The number of bricks to sample.
    pub fresh: u32,
    /// The number of bricks to copy from an earlier field that already holds them.
    pub held: u32,
}

impl ChosenBricks {
    /// The total number of bricks.
    pub fn count(self) -> u32 {
        self.fresh + self.held
    }
}

/// The numbers of bricks that the mesh's cells were given, while they are read back from the
/// GPU.
#[derive(Clone)]
pub struct BrickChoice(Arc<WordProbe>);

impl BrickChoice {
    /// Starts reading the numbers back. Call this once the encoder that chose the bricks is
    /// submitted.
    pub fn start(&self) {
        self.0.start();
    }

    /// The numbers if they have arrived. This does not wait.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<ChosenBricks, ReadbackError>> {
        Some(self.0.poll(device)?.map(chosen))
    }

    /// Waits for the numbers. This is for tests and for tools that can block.
    pub fn wait(&self, device: &wgpu::Device) -> Result<ChosenBricks, ReadbackError> {
        self.0.wait(device).map(chosen)
    }
}

fn chosen(words: Vec<u32>) -> ChosenBricks {
    ChosenBricks {
        fresh: words[0],
        held: words[1],
    }
}

/// Mirrors `Held` in `voxelize.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct GpuHeld {
    offset: [i32; 3],
    exists: u32,
    resolution: [u32; 3],
    _pad: u32,
}

/// Mirrors `Part` in `voxelize.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuPart {
    first: u32,
    end: u32,
}

/// Why a blocking [`Voxelizer::voxelize`] failed.
#[derive(Debug, thiserror::Error)]
pub enum VoxelizeError {
    #[error("cannot read the bricks' count back: {0}")]
    Count(#[from] ReadbackError),
    #[error(transparent)]
    TooManyBricks(#[from] TooManyBricks),
}

impl Voxelizer {
    pub fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        let shader = shader(
            device,
            "distill voxelize",
            shaders::compile(shaders::VOXELIZE)?,
        );
        let layout = |label, entries: &[_]| group_layout(device, label, entries);
        let mesh_layout = layout(
            "distill voxelize mesh",
            &[read(0), read(1), read(2), read(3)],
        );
        let corners_layout = layout(
            "distill voxelize corners",
            &[uniform(0), read_write(1), read_write(2), uniform(3)],
        );
        let grid_layout = layout("distill voxelize grid", &[uniform(0)]);
        let cells_layout = layout(
            "distill voxelize cells",
            &[
                read_write(0),
                read_write(1),
                read_write(2),
                read_write(3),
                read_write(4),
            ],
        );
        let brick_cells_layout = layout(
            "distill voxelize brick cells",
            &[read_write(1), read_write(3)],
        );
        let part_layout = layout("distill voxelize part", &[uniform(0)]);
        let bricks_layout = layout("distill voxelize bricks", &[uniform(0), write_pool(1)]);
        let held_layout = layout("distill voxelize held", &[uniform(2), read(3)]);
        let copy_layout = layout(
            "distill voxelize copy",
            &[uniform(0), write_pool(1), uniform(2), read(3), read_pool(4)],
        );

        let (mesh, grid) = (Some(&mesh_layout), Some(&grid_layout));
        let (corners, cells) = (Some(&corners_layout), Some(&cells_layout));
        let brick_cells = Some(&brick_cells_layout);
        let pipeline = |entry_point, groups: &[_]| {
            let layout = pipeline_layout(device, entry_point, groups);
            pipeline(device, &layout, &shader, entry_point, &[])
        };
        Ok(Self {
            coarse: pipeline("sample_coarse", &[mesh, corners, None, Some(&part_layout)]),
            choose: pipeline("choose", &[None, corners, cells, Some(&held_layout)]),
            count_bricks: pipeline("count_bricks", &[None, corners, cells]),
            bricks: pipeline(
                "sample_bricks",
                &[mesh, grid, brick_cells, Some(&bricks_layout)],
            ),
            copy: pipeline(
                "copy_bricks",
                &[None, grid, brick_cells, Some(&copy_layout)],
            ),
            mesh_layout,
            corners_layout,
            grid_layout,
            cells_layout,
            brick_cells_layout,
            part_layout,
            bricks_layout,
            held_layout,
            copy_layout,
        })
    }

    /// Voxelizes `bvh`'s mesh on `grid`, holding values as far from the surface as `band` says.
    /// Returns the field and the number of bricks it took. The number is not limited by any
    /// budget, but voxelizing fails if it exceeds the GPU's largest pool.
    ///
    /// This waits for the GPU to count the bricks between the passes, so it is for tests and for
    /// tools that can block. To spread the work over frames, see [`Self::prepare`].
    pub fn voxelize(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bvh: &Bvh,
        grid: &SdfGrid,
        band: Band,
    ) -> Result<(SparseSdf, u32), VoxelizeError> {
        let (field, chosen) = self.voxelize_from(device, queue, bvh, grid, band, None)?;
        Ok((field, chosen.count()))
    }

    /// Does the same as [`Self::voxelize`], but copies the bricks that `held`, an earlier field
    /// of the same mesh, already holds. The counts returned say how many bricks were sampled and
    /// how many were copied.
    pub fn voxelize_from(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bvh: &Bvh,
        grid: &SdfGrid,
        band: Band,
        held: Option<&SparseSdf>,
    ) -> Result<(SparseSdf, ChosenBricks), VoxelizeError> {
        let mut voxelization = self.prepare(device, bvh, grid, band, held);
        let mut encoder = device.create_command_encoder(&Default::default());
        self.record_coarse(device, &mut encoder, &voxelization, 0..u32::MAX, None);
        let choice = self.record_choose(&mut encoder, &voxelization);
        queue.submit([encoder.finish()]);
        choice.start();
        let chosen = choice.wait(device)?;
        self.give_pool(device, &mut voxelization, chosen)?;
        let mut encoder = device.create_command_encoder(&Default::default());
        self.record_copies(device, &mut encoder, &voxelization, 0..chosen.held, None);
        self.record_bricks(device, &mut encoder, &voxelization, 0..chosen.fresh, None);
        queue.submit([encoder.finish()]);
        Ok((voxelization.into_field(), chosen))
    }

    /// Voxelizes `bvh`'s mesh on `grid`, but only at the corners of the cells, and gives no cell
    /// a brick. This is a rough look at the mesh on a grid too large for bricks. It is used, for
    /// example, to find how far a pipeline's result reaches, so that the grid it runs on can be
    /// fitted.
    ///
    /// The field's counter is left with the number of bricks that it would take to hold `band`.
    /// The work is recorded into `encoder`, and the field is written once the encoder is
    /// submitted.
    pub fn voxelize_corners(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        bvh: &Bvh,
        grid: &SdfGrid,
        band: Band,
    ) -> SparseSdf {
        let voxelization = self.prepare(device, bvh, grid, band, None);
        self.record_coarse(device, encoder, &voxelization, 0..u32::MAX, None);
        self.record_count(encoder, &voxelization);
        voxelization.into_field()
    }

    /// Uploads `bvh`'s mesh and prepares to voxelize it on `grid`, holding values in bricks as
    /// far from the surface as `band` says.
    ///
    /// `held` is an earlier field of the same mesh. If its voxels lie in the same places as
    /// those of `grid` (see [`SdfGrid::cells_from`]), the bricks it holds are copied instead of
    /// being sampled again. It must not change until they have been copied.
    pub fn prepare(
        &self,
        device: &wgpu::Device,
        bvh: &Bvh,
        grid: &SdfGrid,
        band: Band,
        held: Option<&SparseSdf>,
    ) -> Voxelization {
        let storage = wgpu::BufferUsages::STORAGE;
        // The pool is created once the bricks have been counted.
        let field = SparseSdf::new(device, grid, 0).expect("one brick fits any GPU");
        let band = uniform_buffer(device, "distill voxelize band", &band);
        let words = |label, count: u64| buffer(device, label, count.max(1) * 4, storage);
        let cells = sparse::cells(grid);
        let corner_count = (cells + 1).as_u64vec3().element_product();
        let sided = words("distill corners fixing the sign", corner_count);
        let order = words("distill brick order", cells.as_u64vec3().element_product());
        let sorted = buffer(
            device,
            "distill sorted bricks",
            SORTED_BYTES,
            storage | wgpu::BufferUsages::COPY_SRC,
        );
        let readback = readback_buffer(device, "distill sorted bricks readback", SORTED_BYTES);
        let copied = held.and_then(|held| Copied::new(device, grid, held));

        let bind = |label, layout, buffers: &[_]| buffer_group(device, label, layout, buffers);
        Voxelization {
            mesh: self.mesh_group(device, bvh),
            corners: bind(
                "distill voxelize corners",
                &self.corners_layout,
                &[
                    (0, field.grid_uniform()),
                    (1, field.coarse()),
                    (2, &sided),
                    (3, &band),
                ],
            ),
            grid: bind(
                "distill voxelize grid",
                &self.grid_layout,
                &[(0, field.grid_uniform())],
            ),
            cells: bind(
                "distill voxelize cells",
                &self.cells_layout,
                &[
                    (0, field.table()),
                    (1, field.brick_cells()),
                    (2, field.counter()),
                    (3, &order),
                    (4, &sorted),
                ],
            ),
            brick_cells: bind(
                "distill voxelize brick cells",
                &self.brick_cells_layout,
                &[(1, field.brick_cells()), (3, &order)],
            ),
            held: self.held_group(device, copied.as_ref()),
            field,
            count: Arc::new(WordProbe::new(readback)),
            sorted,
            copied,
            bricks: None,
        }
    }

    /// Uploads `bvh`'s mesh and returns the bind group that holds it.
    fn mesh_group(&self, device: &wgpu::Device, bvh: &Bvh) -> wgpu::BindGroup {
        let upload = |label, contents: &[u8]| {
            filled_buffer(device, label, contents, wgpu::BufferUsages::STORAGE)
        };
        let triangles = bvh.gpu_triangles();
        // A buffer cannot be empty, so a piece of length zero stands for having no boundary.
        let none = [distill_core::GpuBoundary::zeroed()];
        let boundary = match bvh.boundary() {
            [] => &none[..],
            pieces => pieces,
        };
        let triangles = upload("distill triangles", bytemuck::cast_slice(&triangles));
        let nodes = upload("distill bvh nodes", bytemuck::cast_slice(bvh.nodes()));
        let dipoles = upload("distill bvh dipoles", bytemuck::cast_slice(bvh.dipoles()));
        let boundary = upload("distill mesh boundary", bytemuck::cast_slice(boundary));
        buffer_group(
            device,
            "distill voxelize mesh",
            &self.mesh_layout,
            &[(0, &triangles), (1, &nodes), (2, &dipoles), (3, &boundary)],
        )
    }

    /// The bind group that says which bricks `copied` holds. Without `copied`, it says that
    /// there are none.
    fn held_group(&self, device: &wgpu::Device, copied: Option<&Copied>) -> wgpu::BindGroup {
        let bind = |held, table| {
            buffer_group(
                device,
                "distill voxelize held",
                &self.held_layout,
                &[(2, held), (3, table)],
            )
        };
        match copied {
            Some(copied) => bind(&copied.held, &copied.table),
            None => bind(
                &uniform_buffer(device, "distill held bricks", &GpuHeld::default()),
                &buffer(
                    device,
                    "distill no held bricks",
                    4,
                    wgpu::BufferUsages::STORAGE,
                ),
            ),
        }
    }

    /// The bind group that says which `part` of the work a pass does, followed by `entries`.
    fn part_group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        part: Range<u32>,
        entries: &[(u32, wgpu::BindingResource)],
    ) -> wgpu::BindGroup {
        let part = GpuPart {
            first: part.start,
            end: part.end,
        };
        let part = uniform_buffer(device, "distill voxelize part", &part);
        let mut all = vec![(0, part.as_entire_binding())];
        all.extend_from_slice(entries);
        group(device, "distill voxelize part", layout, &all)
    }

    /// Records a pass that samples `layers` of `voxelization`'s coarse grid. The pass is timed
    /// by `timer` if one is given. See [`Voxelization::coarse_layers`].
    pub fn record_coarse(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        voxelization: &Voxelization,
        layers: Range<u32>,
        timer: Option<&PassTimer>,
    ) {
        let n = sparse::cells(voxelization.field.grid()) + 1;
        let layers = layers.start..layers.end.min(n.z);
        if layers.is_empty() {
            return;
        }
        let group = self.part_group(device, &self.part_layout, layers.clone(), &[]);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize coarse"),
            timestamp_writes: timer.map(PassTimer::writes),
        });
        pass.set_pipeline(&self.coarse);
        pass.set_bind_group(0, &voxelization.mesh, &[]);
        pass.set_bind_group(1, &voxelization.corners, &[]);
        pass.set_bind_group(3, &group, &[]);
        dispatch_over(&mut pass, WORKGROUP_SIZE, n.with_z(layers.len() as u32));
        drop(pass);
        if let Some(timer) = timer {
            timer.resolve(encoder);
        }
    }

    /// Records the pass that gives bricks to the cells near the surface, and separates the
    /// bricks to copy from those to sample. Every layer of the coarse grid must be recorded
    /// first. Once the encoder is submitted, start reading the choice that this returns, which
    /// [`Self::give_pool`] needs.
    pub fn record_choose(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        voxelization: &Voxelization,
    ) -> BrickChoice {
        let n = sparse::cells(voxelization.field.grid());
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize choose"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.choose);
        pass.set_bind_group(1, &voxelization.corners, &[]);
        pass.set_bind_group(2, &voxelization.cells, &[]);
        pass.set_bind_group(3, &voxelization.held, &[]);
        dispatch_over(&mut pass, WORKGROUP_SIZE, n);
        drop(pass);
        encoder.copy_buffer_to_buffer(
            &voxelization.sorted,
            0,
            voxelization.count.buffer(),
            0,
            SORTED_BYTES,
        );
        BrickChoice(voxelization.count.clone())
    }

    /// Records a pass that counts the cells that need a brick, but gives them none. It is used
    /// instead of [`Self::record_choose`] and the passes for bricks, so that the field consists
    /// only of its corners. Every layer of the coarse grid must be recorded first. See
    /// [`Self::voxelize_corners`].
    pub fn record_count(&self, encoder: &mut wgpu::CommandEncoder, voxelization: &Voxelization) {
        let n = sparse::cells(voxelization.field.grid());
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize count"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.count_bricks);
        pass.set_bind_group(1, &voxelization.corners, &[]);
        pass.set_bind_group(2, &voxelization.cells, &[]);
        dispatch_over(&mut pass, WORKGROUP_SIZE, n);
    }

    /// Gives `voxelization`'s field a pool for the bricks in `chosen`, which come from
    /// [`BrickChoice`].
    pub fn give_pool(
        &self,
        device: &wgpu::Device,
        voxelization: &mut Voxelization,
        chosen: ChosenBricks,
    ) -> Result<(), TooManyBricks> {
        voxelization.field.set_capacity(device, chosen.count())?;
        voxelization.bricks = Some(chosen);
        Ok(())
    }

    /// Records a pass that samples some of `voxelization`'s bricks. `bricks` is a range within
    /// those to sample. The pass is timed by `timer` if one is given.
    ///
    /// # Panics
    ///
    /// Panics if [`Self::give_pool`] has not been called.
    pub fn record_bricks(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        voxelization: &Voxelization,
        bricks: Range<u32>,
        timer: Option<&PassTimer>,
    ) {
        let chosen = voxelization.bricks.expect("the bricks have a pool");
        let bricks = bricks.start..bricks.end.min(chosen.fresh);
        if bricks.is_empty() {
            return;
        }
        let group = self.part_group(
            device,
            &self.bricks_layout,
            bricks.clone(),
            &[(1, TextureView(voxelization.field.pool_view()))],
        );
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize bricks"),
            timestamp_writes: timer.map(PassTimer::writes),
        });
        pass.set_pipeline(&self.bricks);
        pass.set_bind_group(0, &voxelization.mesh, &[]);
        pass.set_bind_group(1, &voxelization.grid, &[]);
        pass.set_bind_group(2, &voxelization.brick_cells, &[]);
        pass.set_bind_group(3, &group, &[]);
        dispatch_each(&mut pass, bricks.len() as u32);
        drop(pass);
        if let Some(timer) = timer {
            timer.resolve(encoder);
        }
    }

    /// Records a pass that copies some of the bricks that the earlier field already holds.
    /// `bricks` is a range within those to copy. See [`Self::record_bricks`] for the others.
    ///
    /// # Panics
    ///
    /// Panics if [`Self::give_pool`] has not been called.
    pub fn record_copies(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        voxelization: &Voxelization,
        bricks: Range<u32>,
        timer: Option<&PassTimer>,
    ) {
        let chosen = voxelization.bricks.expect("the bricks have a pool");
        let bricks = bricks.start..bricks.end.min(chosen.held);
        let Some(copied) = voxelization.copied.as_ref().filter(|_| !bricks.is_empty()) else {
            return;
        };
        let group = self.part_group(
            device,
            &self.copy_layout,
            bricks.clone(),
            &[
                (1, TextureView(voxelization.field.pool_view())),
                (2, copied.held.as_entire_binding()),
                (3, copied.table.as_entire_binding()),
                (4, TextureView(&copied.pool)),
            ],
        );
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize copy"),
            timestamp_writes: timer.map(PassTimer::writes),
        });
        pass.set_pipeline(&self.copy);
        pass.set_bind_group(1, &voxelization.grid, &[]);
        pass.set_bind_group(2, &voxelization.brick_cells, &[]);
        pass.set_bind_group(3, &group, &[]);
        dispatch_each(&mut pass, bricks.len() as u32);
        drop(pass);
        if let Some(timer) = timer {
            timer.resolve(encoder);
        }
    }
}

/// Dispatches one workgroup for each of `count` bricks.
fn dispatch_each(pass: &mut wgpu::ComputePass, count: u32) {
    let groups = workgroups(count);
    pass.dispatch_workgroups(groups.x, groups.y, groups.z);
}

impl Voxelization {
    /// The number of layers along z in the coarse grid, and the number of points in each layer.
    /// [`Voxelizer::record_coarse`] samples a part of these layers.
    pub fn coarse_layers(&self) -> (u32, u64) {
        let n = sparse::cells(self.field.grid()) + 1;
        (n.z, u64::from(n.x) * u64::from(n.y))
    }

    /// The field. Call this once every brick has been recorded.
    pub fn into_field(self) -> SparseSdf {
        self.field
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{format::GpuSdfGrid, shaders::tests::binding_size};

    #[test]
    fn kernel_validates_and_matches_uploaded_layouts() {
        let module = shaders::compile(shaders::VOXELIZE)
            .unwrap_or_else(|e| panic!("{e}"))
            .module;
        assert_eq!(
            binding_size(&module, "triangles") as usize,
            size_of::<distill_core::GpuTriangle>()
        );
        assert_eq!(
            binding_size(&module, "bvh_nodes") as usize,
            size_of::<distill_core::GpuBvhNode>()
        );
        assert_eq!(
            binding_size(&module, "grid") as usize,
            size_of::<GpuSdfGrid>()
        );
        assert_eq!(binding_size(&module, "part") as usize, size_of::<GpuPart>());
        assert_eq!(binding_size(&module, "held") as usize, size_of::<GpuHeld>());
        assert_eq!(u64::from(binding_size(&module, "sorted")), SORTED_BYTES);
        assert_eq!(
            binding_size(&module, "dipoles") as usize,
            size_of::<distill_core::GpuDipole>()
        );
        assert_eq!(
            binding_size(&module, "boundary") as usize,
            size_of::<distill_core::GpuBoundary>()
        );
    }
}
