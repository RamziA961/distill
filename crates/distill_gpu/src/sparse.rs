//! A sparse field on the GPU: a coarse grid holding the field at every cell's corners, and
//! bricks of fine voxels in the cells near the surface. See `sparse.wesl`, and
//! `distill_core::SparseField`, which reads the same field on the CPU.

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use distill_core::{BRICK, SdfGrid, SparseField};
use glam::UVec3;
use wgpu::util::DeviceExt;

use crate::{
    Depths, ReadMap, ReadbackError,
    depths::READ_MAP_WORDS,
    readback::WordProbe,
    voxelize::{GpuSdfGrid, SDF_FORMAT},
};

/// Values a brick holds along each side: its own [`BRICK`]³ voxels and the next cell's
/// first layer. Must match `SIDE` in `sparse.wesl`.
pub const BRICK_SIDE: u32 = BRICK + 1;

/// Values each brick holds.
pub const BRICK_VOXELS: u32 = BRICK_SIDE * BRICK_SIDE * BRICK_SIDE;

/// Cells along each axis of `grid`.
pub(crate) fn cells(grid: &SdfGrid) -> UVec3 {
    (grid.resolution + BRICK - 1) / BRICK
}

/// Bytes of the largest buffer a field for `grid` keeps: its coarse grid, a value at each
/// cell's corners, or its marks, one for each cell.
fn largest_buffer_bytes(grid: &SdfGrid) -> u64 {
    let cells = cells(grid).as_u64vec3();
    ((cells + 1).element_product() * 4).max(MARKS_HEADER_BYTES + cells.element_product() * 4)
}

/// How many bricks a field's cells asked for, on its way back from the GPU: more than a
/// pool's capacity if it ran out.
#[derive(Clone)]
pub struct BrickCount(Arc<WordProbe>);

impl BrickCount {
    /// Starts reading the count back, once the encoder that wrote it is submitted.
    pub fn start(&self) {
        self.0.start();
    }

    /// The count, once it is back, without waiting.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<u32, ReadbackError>> {
        Some(self.0.poll(device)?.map(|words| words[0]))
    }

    /// Waits for the count. For tests and tools that block.
    pub fn wait(&self, device: &wgpu::Device) -> Result<u32, ReadbackError> {
        self.0.wait(device).map(|words| words[0])
    }
}

/// What a step found as it wrote a field, kept beside the field's brick count: whether its
/// pool ran out, and whether its surface reaches into a cell it gave no brick; and, from
/// the steps before too, whether the field is whole. Mirrors the flags in `sparse.wesl`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldFlags(pub u32);

impl FieldFlags {
    /// The step asked for more bricks than its pool holds.
    pub const OVERFLOWED: u32 = 1;
    /// The step's surface comes within the band of a cell it gave no brick, even after
    /// its rounds of giving bricks to the cells it found so: a march cannot cross its
    /// empty cells in one step, but it is read back, a hole there at worst.
    pub const LEAKED: u32 = 4;
    /// The field, or one a step before read, ran out of bricks: cells near its surface
    /// may have none at all. Not read back until the run is done again with room.
    pub const NOT_WHOLE: u32 = 8;

    pub fn overflowed(self) -> bool {
        self.0 & Self::OVERFLOWED != 0
    }

    pub fn leaked(self) -> bool {
        self.0 & Self::LEAKED != 0
    }

    /// Whether it, and every field a step before read, had bricks for every cell that
    /// asked for one.
    pub fn is_whole(self) -> bool {
        self.0 & Self::NOT_WHOLE == 0
    }
}

/// What one of a run's steps asked for and found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepCount {
    /// Bricks its cells asked for: more than its pool's capacity if it ran out.
    pub bricks: u32,
    pub flags: FieldFlags,
    /// In a run, the depths of its input, in model units, at which it read values outside
    /// its input's bricks that changed its result at voxels within its output's band: none
    /// if its input held all it needed, and otherwise those its input should hold too for
    /// it to be exact (see `script.wesl`).
    pub unheld: Depths,
    /// In a rough look, at which depths it reads its input for each of its result's.
    pub reads: Option<ReadMap>,
}

/// The counts of a run's steps, on their way back from the GPU.
#[derive(Clone)]
pub struct StepCounts(Arc<WordProbe>);

impl StepCounts {
    /// Starts reading them back, once the encoder that wrote them is submitted.
    pub fn start(&self) {
        self.0.start();
    }

    /// The counts, in the order the steps were recorded, once back, without waiting.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<Vec<StepCount>, ReadbackError>> {
        Some(self.0.poll(device)?.map(step_counts))
    }

    /// Waits for the counts. For tests and tools that block.
    pub fn wait(&self, device: &wgpu::Device) -> Result<Vec<StepCount>, ReadbackError> {
        self.0.wait(device).map(step_counts)
    }
}

fn step_counts(words: Vec<u32>) -> Vec<StepCount> {
    // As `report_run_reads` in `script.wesl` leaves them.
    let side = |far: u32, nearest: u32| {
        (nearest != 0).then(|| {
            let near = f32::from_bits(f32::INFINITY.to_bits() - nearest);
            (near, f32::from_bits(far))
        })
    };
    let (counts, _) = words.as_chunks::<{ COUNTER_BYTES as usize / 4 }>();
    counts
        .iter()
        .map(|words| {
            let mut unheld = Depths::NONE;
            if let Some((near, far)) = side(words[4], words[6]) {
                unheld = unheld.and(Depths::range(-far, -near));
            }
            if let Some((near, far)) = side(words[5], words[7]) {
                unheld = unheld.and(Depths::range(near, far));
            }
            StepCount {
                bricks: words[0],
                flags: FieldFlags(words[1]),
                unheld,
                reads: ReadMap::from_words(f32::from_bits(words[3]), &words[8..]),
            }
        })
        .collect()
}

/// The bricks and flags each of a run's steps gave, each copied as its step is recorded: a
/// field's counter holds only the count of the step that wrote it last, and a run writes
/// its fields in turn.
pub struct BrickTally {
    readback: wgpu::Buffer,
    steps: u32,
    recorded: u32,
}

impl BrickTally {
    /// A tally for up to `steps` steps.
    pub fn new(device: &wgpu::Device, steps: u32) -> Self {
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("distill brick count readback"),
            size: COUNTER_BYTES * u64::from(steps.max(1)),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            readback,
            steps,
            recorded: 0,
        }
    }

    /// Records copying how many bricks `field`'s cells asked for, its flags and what its
    /// step read, after the work recorded before it in `encoder`: right after the step
    /// that wrote it.
    pub fn record(&mut self, encoder: &mut wgpu::CommandEncoder, field: &SparseSdf) {
        assert!(
            self.recorded < self.steps,
            "more steps than the tally holds"
        );
        let offset = COUNTER_BYTES * u64::from(self.recorded);
        encoder.copy_buffer_to_buffer(&field.counter, 0, &self.readback, offset, COUNTER_BYTES);
        self.recorded += 1;
    }

    /// The counts, to read back once the encoder is submitted.
    pub fn finish(self) -> StepCounts {
        StepCounts(Arc::new(WordProbe::new(self.readback)))
    }
}

/// Bytes of a field's counter: its count, flags, the first brick of the latest round of
/// bricks given, how deep the bins of its read map are, how far and how near its step read
/// inside and outside its input's surface, and the map. Mirrors `Counter` in `sparse.wesl`.
const COUNTER_BYTES: u64 = 32 + 4 * READ_MAP_WORDS as u64;

/// Bytes before a field's marks: how many cells the latest round of a step found leaks
/// in, and padding. Mirrors `Marks` in `sparse.wesl`.
const MARKS_HEADER_BYTES: u64 = 16;

/// The depths a field holds its values in bricks at, in voxels: within the surface's band,
/// and those the step after it reads, with no bricks between. Mirrors `Band` in
/// `sparse.wesl`.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Band {
    /// Each range's low and high end, and padding; past the last, ends that hold nothing.
    ranges: [[f32; 4]; Depths::MOST],
}

impl std::fmt::Debug for Band {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.depths().fmt(f)
    }
}

impl Band {
    const UNUSED: [f32; 4] = [f32::MAX, f32::MIN, 0.0, 0.0];

    /// How far from the surface every field holds its values, in voxels: as far as reading
    /// the surface and its normals needs, as `distill_core`'s sparse fields do.
    pub const SURFACE_VOXELS: f32 = distill_core::sparse::BAND_VOXELS;

    /// The band about the surface, and no further.
    pub const SURFACE: Self = Self {
        ranges: [
            [-Self::SURFACE_VOXELS, Self::SURFACE_VOXELS, 0.0, 0.0],
            Self::UNUSED,
            Self::UNUSED,
            Self::UNUSED,
        ],
    };

    /// The surface's band and as wide a one about each of `depths`, in voxels. Those less
    /// than a brick apart are held as one, as no cell lies between them.
    pub fn about(depths: Depths) -> Self {
        let held = depths
            .and(Depths::range(0.0, 0.0))
            .grown(Self::SURFACE_VOXELS)
            .joined(BRICK as f32);
        let mut ranges = [Self::UNUSED; Depths::MOST];
        for (range, [low, high]) in ranges.iter_mut().zip(held.ranges()) {
            *range = [*low, *high, 0.0, 0.0];
        }
        Self { ranges }
    }

    /// The depths it holds, in voxels.
    pub fn depths(&self) -> Depths {
        self.ranges
            .iter()
            .filter(|range| range[0] <= range[1])
            .fold(Depths::NONE, |all, range| {
                all.and(Depths::range(range[0], range[1]))
            })
    }
}

impl Default for Band {
    fn default() -> Self {
        Self::SURFACE
    }
}

/// Why a pool could not be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{count} bricks are more than this GPU's largest 3D texture, {side} texels a side, holds")]
pub struct TooManyBricks {
    pub count: u32,
    pub side: u32,
}

/// A field held sparsely on the GPU, for one grid: its coarse grid, its table of bricks and
/// the pool they are in. Whatever writes it fills them; see [`crate::Voxelizer`].
pub struct SparseSdf {
    grid: SdfGrid,
    grid_uniform: wgpu::Buffer,
    /// The field at the cells' corners, in voxels, `cells + 1` along each axis, x fastest.
    coarse: wgpu::Buffer,
    /// Each cell's brick, or none.
    table: wgpu::Buffer,
    /// Each brick's cell, as many as there are cells.
    brick_cells: wgpu::Buffer,
    /// How many bricks were given out, which can pass the pool's capacity, and the flags
    /// of the step that wrote it: see [`FieldFlags`].
    counter: wgpu::Buffer,
    /// The workgroups of an indirect dispatch over the bricks in the pool.
    dispatch: wgpu::Buffer,
    /// The cells a step writing it found its surface leaked into, and how many: see
    /// `Marks` in `sparse.wesl`.
    marks: wgpu::Buffer,
    pool: Pool,
    /// Samples the pool linearly, within one brick at a time.
    sampler: wgpu::Sampler,
}

impl std::fmt::Debug for SparseSdf {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("SparseSdf")
            .field("grid", &self.grid)
            .field("capacity", &self.pool.capacity)
            .finish_non_exhaustive()
    }
}

/// The bricks' pool: a 3D atlas of bricks, each [`BRICK_SIDE`]³ texels.
struct Pool {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    /// Bricks it holds: at least as many as were asked for, as an atlas is whole rows.
    capacity: u32,
    /// Bricks it was asked to hold.
    asked: u32,
}

impl SparseSdf {
    /// A field for `grid` with room for `capacity` bricks, holding nothing yet.
    pub fn new(
        device: &wgpu::Device,
        grid: &SdfGrid,
        capacity: u32,
    ) -> Result<Self, TooManyBricks> {
        assert!(
            Self::fits(device, grid),
            "a field for a grid of {} voxels takes buffers larger than the GPU binds; \
             see SparseSdf::fits",
            grid.resolution
        );
        let cells = cells(grid);
        // Copied to read back, or written from the CPU.
        let storage = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_SRC
            | wgpu::BufferUsages::COPY_DST;
        let words = |label, count: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: count.max(1) * 4,
                usage: storage,
                mapped_at_creation: false,
            })
        };
        let corners = (cells + 1).as_u64vec3().element_product();
        let cell_count = cells.as_u64vec3().element_product();
        Ok(Self {
            grid: *grid,
            grid_uniform: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("distill sparse grid"),
                contents: bytemuck::bytes_of(&GpuSdfGrid::from(grid)),
                usage: wgpu::BufferUsages::UNIFORM,
            }),
            coarse: words("distill coarse", corners),
            table: words("distill brick table", cell_count),
            brick_cells: words("distill brick cells", cell_count),
            counter: words("distill brick count", COUNTER_BYTES / 4),
            marks: words("distill leak marks", MARKS_HEADER_BYTES / 4 + cell_count),
            dispatch: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("distill brick dispatch"),
                size: 12,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
                mapped_at_creation: false,
            }),
            pool: Pool::new(device, capacity)?,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("distill brick sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
        })
    }

    /// The field `field` holds, put on the GPU as half floats, with room for its bricks and
    /// no more.
    pub fn upload(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        field: &SparseField,
    ) -> Result<Self, TooManyBricks> {
        let grid = field.grid();
        let count = u32::try_from(field.brick_count()).expect("fewer bricks than cells");
        let sdf = Self::new(device, &grid, count)?;
        // In voxels, rounded to half floats as the GPU's own fields are.
        let coarse: Vec<f32> = field
            .coarse()
            .iter()
            .map(|value| half::f16::from_f32(value / grid.voxel_size).to_f32())
            .collect();
        queue.write_buffer(&sdf.coarse, 0, bytemuck::cast_slice(&coarse));
        queue.write_buffer(&sdf.table, 0, bytemuck::cast_slice(field.table()));
        let mut brick_cells = vec![0u32; count as usize];
        for (cell, &slot) in field.table().iter().enumerate() {
            if let Some(brick) = brick_cells.get_mut(slot as usize) {
                *brick = cell as u32;
            }
        }
        queue.write_buffer(&sdf.brick_cells, 0, bytemuck::cast_slice(&brick_cells));
        queue.write_buffer(
            &sdf.counter,
            0,
            bytemuck::bytes_of(&[count, 0, 0, 0, 0, 0, 0, 0]),
        );
        let size = sdf.pool.texture.size();
        let n = UVec3::new(size.width, size.height, size.depth_or_array_layers);
        let atlas = n / BRICK_SIDE;
        let mut texels = vec![0.0; n.element_product() as usize];
        let side = BRICK_SIDE as usize;
        for (slot, brick) in field.bricks().chunks_exact(side.pow(3)).enumerate() {
            let slot = slot as u32;
            let origin = UVec3::new(
                slot % atlas.x,
                (slot / atlas.x) % atlas.y,
                slot / (atlas.x * atlas.y),
            ) * BRICK_SIDE;
            for (row, values) in brick.chunks_exact(side).enumerate() {
                let (y, z) = (row % side, row / side);
                let start = origin.x as usize
                    + (origin.y as usize + y) * n.x as usize
                    + (origin.z as usize + z) * (n.x * n.y) as usize;
                texels[start..start + side].copy_from_slice(values);
            }
        }
        queue.write_texture(
            sdf.pool.texture.as_image_copy(),
            &crate::sdf_texels(&grid, &texels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(n.x * crate::SDF_TEXEL_BYTES),
                rows_per_image: Some(n.y),
            },
            size,
        );
        Ok(sdf)
    }

    pub fn grid(&self) -> &SdfGrid {
        &self.grid
    }

    /// Bricks the pool holds.
    pub fn capacity(&self) -> u32 {
        self.pool.capacity
    }

    /// Bricks the pool was asked to hold, which [`Self::capacity`] rounds up: what tells
    /// whether this field is as large as one made anew would be.
    pub fn asked_capacity(&self) -> u32 {
        self.pool.asked
    }

    /// Bytes the pool takes on the GPU.
    pub fn pool_bytes(&self) -> u64 {
        let size = self.pool.texture.size();
        u64::from(size.width)
            * u64::from(size.height)
            * u64::from(size.depth_or_array_layers)
            * u64::from(crate::SDF_TEXEL_BYTES)
    }

    /// Makes the pool hold `capacity` bricks, dropping what it held.
    pub fn set_capacity(
        &mut self,
        device: &wgpu::Device,
        capacity: u32,
    ) -> Result<(), TooManyBricks> {
        self.pool = Pool::new(device, capacity)?;
        Ok(())
    }

    /// Records reading back how many bricks the field's cells asked for, after the work
    /// recorded before it in `encoder`. Start reading once the encoder is submitted.
    pub fn record_count(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
    ) -> BrickCount {
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("distill brick count readback"),
            size: 4,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_buffer_to_buffer(&self.counter, 0, &readback, 0, 4);
        BrickCount(Arc::new(WordProbe::new(readback)))
    }

    /// Whether a field for `grid` fits `device`: whether the largest buffer it keeps, its
    /// coarse grid, fits the GPU's largest storage binding.
    /// A field is made only for a grid that fits.
    pub fn fits(device: &wgpu::Device, grid: &SdfGrid) -> bool {
        let limits = device.limits();
        let most = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        largest_buffer_bytes(grid) <= most
    }

    /// The most bricks a pool on `device` holds: as many as its largest 3D texture does.
    pub fn most_bricks(device: &wgpu::Device) -> u32 {
        let most = device.limits().max_texture_dimension_3d / BRICK_SIDE;
        most.saturating_mul(most).saturating_mul(most)
    }

    pub(crate) fn grid_uniform(&self) -> &wgpu::Buffer {
        &self.grid_uniform
    }

    /// The field at the cells' corners, which `sparse_field.wesl` binds as `field_coarse`.
    /// This and [`Self::table`], [`Self::pool_view`] and [`Self::sampler`] are for a host
    /// binding the field in a group of its own, under a `sparse_field` module of its own.
    pub fn coarse(&self) -> &wgpu::Buffer {
        &self.coarse
    }

    /// Each cell's brick: `field_table`.
    pub fn table(&self) -> &wgpu::Buffer {
        &self.table
    }

    /// Samples the pool: `field_sampler`.
    pub fn sampler(&self) -> &wgpu::Sampler {
        &self.sampler
    }

    pub(crate) fn brick_cells(&self) -> &wgpu::Buffer {
        &self.brick_cells
    }

    /// Its counter, `COUNTER_BYTES` long: the bricks given out, and the flags of what the
    /// step that wrote it found, as [`FieldFlags`].
    pub fn counter(&self) -> &wgpu::Buffer {
        &self.counter
    }

    pub(crate) fn marks(&self) -> &wgpu::Buffer {
        &self.marks
    }

    pub(crate) fn dispatch(&self) -> &wgpu::Buffer {
        &self.dispatch
    }

    pub(crate) fn pool_texture(&self) -> &wgpu::Texture {
        &self.pool.texture
    }

    /// The pool of bricks: `field_pool`.
    pub fn pool_view(&self) -> &wgpu::TextureView {
        &self.pool.view
    }

    /// The layout of the bind group [`Self::read_group`] makes: `sparse.wesl`'s group 0.
    pub(crate) fn read_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let storage = |binding| {
            entry(
                binding,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            )
        };
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("distill sparse field"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                storage(1),
                storage(2),
                entry(
                    3,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                ),
                entry(
                    4,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        })
    }

    /// The bind group reading this field through `sparse.wesl`, in `layout` from
    /// [`Self::read_layout`].
    pub(crate) fn read_group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distill sparse field"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.grid_uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.coarse.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.table.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&self.pool.view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }
}

/// The bricks along x, y and z of an atlas holding at least `capacity` bricks, one at the
/// least, at most `most` along any axis: as few layers as it can be, then as few rows in
/// each, then as few bricks in each row, so it holds less than a row more than asked.
fn atlas(capacity: u32, most: u32) -> (u32, u32, u32) {
    let capacity = capacity.max(1);
    let deep = capacity.div_ceil(most * most).max(1);
    let down = capacity.div_ceil(most * deep).clamp(1, most);
    let across = capacity.div_ceil(down * deep).clamp(1, most);
    (across, down, deep)
}

impl Pool {
    /// A pool of at least `capacity` bricks, at least one, laid out as an atlas no wider than
    /// the device's largest 3D texture along any axis.
    fn new(device: &wgpu::Device, capacity: u32) -> Result<Self, TooManyBricks> {
        let side = device.limits().max_texture_dimension_3d;
        let most = (side / BRICK_SIDE).max(1);
        if capacity > SparseSdf::most_bricks(device) {
            return Err(TooManyBricks {
                count: capacity,
                side,
            });
        }
        let (across, down, deep) = atlas(capacity, most);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("distill brick pool"),
            size: wgpu::Extent3d {
                width: across * BRICK_SIDE,
                height: down * BRICK_SIDE,
                depth_or_array_layers: deep * BRICK_SIDE,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: SDF_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        Ok(Self {
            view: texture.create_view(&Default::default()),
            texture,
            capacity: across * down * deep,
            asked: capacity,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shaders::{self, tests::binding_size};

    /// An atlas holds what it is asked for, and less than a row of its widest layer more:
    /// one brick past a full layer takes a second layer of one row, not a whole one.
    #[test]
    fn an_atlas_holds_what_it_is_asked_for_and_little_more() {
        let most = 227;
        for capacity in [
            0,
            1,
            2,
            226,
            227,
            228,
            51_529,
            51_530,
            184_112,
            206_116,
            most * most * most,
        ] {
            let (across, down, deep) = atlas(capacity, most);
            assert!(across <= most && down <= most && deep <= most, "{capacity}");
            let held = across * down * deep;
            assert!(held >= capacity.max(1), "{capacity}: holds {held}");
            assert!(
                held - capacity.max(1) < across * deep,
                "{capacity}: holds {held}"
            );
        }
        assert_eq!(atlas(51_530, most), (227, 114, 2));
    }

    #[test]
    fn the_field_bindings_match_uploaded_layouts() {
        // Imported, the field's bindings are renamed: check them in their own module.
        let sparse = shaders::LIBRARY
            .into_iter()
            .find(|file| file.name == "sparse_field")
            .unwrap();
        let module = shaders::compile(sparse).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            binding_size(&module, "grid") as usize,
            size_of::<GpuSdfGrid>()
        );
    }
}
