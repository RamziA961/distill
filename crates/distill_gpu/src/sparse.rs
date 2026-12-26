//! A sparse field on the GPU: a coarse grid holding the field at every cell's corners, and
//! bricks of fine voxels in the cells near the surface. See `sparse.wesl`, and
//! `distill_core::SparseField`, which reads the same field on the CPU.

use std::sync::Arc;

use distill_core::{BRICK, SdfGrid, SparseField};
use glam::UVec3;

use crate::{
    Band, BrickCount,
    format::{GpuSdfGrid, SDF_FORMAT},
    readback::WordProbe,
    step_scratch,
    wgpu_helpers::{
        buffer, group, group_layout, read, read_pool, readback_buffer, sampler, uniform,
        uniform_buffer,
    },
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

/// Bytes of the largest buffer a field for `grid` keeps: its values at the cells' corners,
/// or its marks, one for each cell.
fn largest_buffer_bytes(grid: &SdfGrid) -> u64 {
    let cells = cells(grid).as_u64vec3();
    let corners = (cells + 1).element_product() * 4;
    corners.max(MARKS_HEADER_BYTES + cells.element_product() * 4)
}

/// The bytes of the largest storage buffer `device` binds.
fn most_buffer_bytes(device: &wgpu::Device) -> u64 {
    let limits = device.limits();
    limits
        .max_storage_buffer_binding_size
        .min(limits.max_buffer_size)
}

/// Bytes of a field's counter: its count, flags, the first brick of the latest round of
/// bricks given and of the part of it being written, how far its step read inside and
/// outside its input's surface, and padding. Mirrors `Counter` in `sparse.wesl`.
const COUNTER_BYTES: u64 = 32;

/// Bytes before a field's marks: how many cells the latest round of a step found leaks
/// in, and padding. Mirrors `Marks` in `sparse.wesl`.
const MARKS_HEADER_BYTES: u64 = 16;

/// A sparse field, and how far from its surface it holds values in bricks.
#[derive(Clone, Copy, Debug)]
pub struct Banded<'a> {
    pub field: &'a SparseSdf,
    pub band: Band,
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
        let words = |label, count: u64| buffer(device, label, count.max(1) * 4, storage);
        let corners = (cells + 1).as_u64vec3().element_product();
        let cell_count = cells.as_u64vec3().element_product();
        Ok(Self {
            grid: *grid,
            grid_uniform: uniform_buffer(device, "distill sparse grid", &GpuSdfGrid::from(grid)),
            coarse: words("distill coarse", corners),
            table: words("distill brick table", cell_count),
            brick_cells: words("distill brick cells", cell_count),
            counter: words("distill brick count", COUNTER_BYTES / 4),
            marks: words("distill leak marks", MARKS_HEADER_BYTES / 4 + cell_count),
            dispatch: buffer(
                device,
                "distill brick dispatch",
                12,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
            ),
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

    /// It, as a field holding values in bricks within `band` of its surface.
    pub fn banded(&self, band: Band) -> Banded<'_> {
        Banded { field: self, band }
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
        let readback = readback_buffer(device, "distill brick count readback", 4);
        encoder.copy_buffer_to_buffer(&self.counter, 0, &readback, 0, 4);
        BrickCount(Arc::new(WordProbe::new(readback)))
    }

    /// Whether a field for `grid` fits `device`: whether the largest buffer it keeps, or
    /// any step run on it takes, fits the GPU's largest storage binding. A field is made
    /// only for a grid that fits.
    pub fn fits(device: &wgpu::Device, grid: &SdfGrid) -> bool {
        let most = most_buffer_bytes(device);
        largest_buffer_bytes(grid) <= most
            && step_scratch::fits(cells(grid), &device.limits(), most)
    }

    /// The most bricks a pool on `device` holds: as many as its largest 3D texture does,
    /// and as any step can run on.
    pub fn most_bricks(device: &wgpu::Device) -> u32 {
        let limits = device.limits();
        let most = limits.max_texture_dimension_3d / BRICK_SIDE;
        let steps = step_scratch::most_bricks(&limits, most_buffer_bytes(device));
        most_asked(steps, most.max(1))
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
    /// step that wrote it found, as [`crate::FieldFlags`].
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
        group_layout(
            device,
            "distill sparse field",
            &[uniform(0), read(1), read(2), read_pool(3), sampler(4)],
        )
    }

    /// The bind group reading this field through `sparse.wesl`, in `layout` from
    /// [`Self::read_layout`].
    pub(crate) fn read_group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
    ) -> wgpu::BindGroup {
        group(
            device,
            "distill sparse field",
            layout,
            &[
                (0, self.grid_uniform.as_entire_binding()),
                (1, self.coarse.as_entire_binding()),
                (2, self.table.as_entire_binding()),
                (3, wgpu::BindingResource::TextureView(&self.pool.view)),
                (4, wgpu::BindingResource::Sampler(&self.sampler)),
            ],
        )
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

/// The most bricks that can be asked of [`atlas`] without getting more than `capacity`, as it rounds
/// up. `most` is how many bricks fit along an axis.
fn most_asked(capacity: u32, most: u32) -> u32 {
    // Rounding up adds less than one brick to each row.
    let rows = capacity.div_ceil(most) + capacity.div_ceil(most.saturating_mul(most));
    let all = most.saturating_mul(most).saturating_mul(most);
    all.min(capacity.saturating_sub(rows)).max(1)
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
        let mut usage = wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        // A browser wipes a texture as it is first used. Chromium's have the GPU clear one that
        // can be drawn to, but copy zeros into any other from the CPU's memory: for a large
        // pool that takes about 60 ms, which also makes the work it is timed with seem slow,
        // and what follows be cut into needlessly small parts.
        if cfg!(target_arch = "wasm32") {
            usage |= wgpu::TextureUsages::RENDER_ATTACHMENT;
        }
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
            usage,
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

    /// Asking for up to the most that may be asked never gives an atlas larger than the limit.
    #[test]
    fn an_atlas_rounds_up_to_no_more_than_the_steps_take() {
        for most in [28, 227, 1820] {
            for limit in [1_000, 131_072, 414_252, 524_288, 6_628_035] {
                let asked = most_asked(limit, most);
                let few = asked.min(3_000);
                for capacity in (asked - few + 1..=asked).chain([1, asked / 2, asked / 3 + 1]) {
                    let (across, down, deep) = atlas(capacity, most);
                    let held = across * down * deep;
                    assert!(
                        (capacity.max(1)..=limit).contains(&held),
                        "{capacity}: {held}"
                    );
                }
                let all = limit.min(most.saturating_pow(3));
                assert!(f64::from(asked) > 0.95 * f64::from(all), "{asked} of {all}");
            }
        }
    }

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
        let module = shaders::compile(sparse)
            .unwrap_or_else(|e| panic!("{e}"))
            .module;
        assert_eq!(
            binding_size(&module, "grid") as usize,
            size_of::<GpuSdfGrid>()
        );
    }
}
