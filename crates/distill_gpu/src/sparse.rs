//! A field on the GPU, and the room it has for bricks. The comment at the top of `sparse.wesl`
//! explains how a field is stored, and `distill_core::SparseField` is the same kind of field on the
//! CPU.

use std::sync::Arc;

use distill_core::{BRICK, SdfGrid, SparseField};
use glam::UVec3;

use crate::{
    Band,
    counts::BrickCount,
    format::{GpuSdfGrid, SDF_FORMAT},
    readback::WordProbe,
    step_scratch,
    wgpu_helpers::{
        buffer, group, group_layout, read, read_pool, readback_buffer, sampler, uniform,
        uniform_buffer,
    },
};

/// The number of values a brick holds along each side: its own [`BRICK`] voxels, and the first
/// layer of the next cell. Must match `SIDE` in `sparse.wesl`.
pub const BRICK_SIDE: u32 = BRICK + 1;

/// How many values a brick holds: 9 along each side, which are the 8 voxels of its cell and the
/// first of the next.
pub const BRICK_VOXELS: u32 = BRICK_SIDE * BRICK_SIDE * BRICK_SIDE;

/// The number of cells along each axis of `grid`.
pub(crate) fn cells(grid: &SdfGrid) -> UVec3 {
    (grid.resolution + BRICK - 1) / BRICK
}

/// The size in bytes of the largest buffer that a field for `grid` keeps. This holds either its
/// values at the corners of the cells, or its marks, of which there is one for each cell.
fn largest_buffer_bytes(grid: &SdfGrid) -> u64 {
    let cells = cells(grid).as_u64vec3();
    let corners = (cells + 1).element_product() * 4;
    corners.max(MARKS_HEADER_BYTES + cells.element_product() * 4)
}

/// The size in bytes of the largest storage buffer that `device` can bind.
fn most_buffer_bytes(device: &wgpu::Device) -> u64 {
    let limits = device.limits();
    limits
        .max_storage_buffer_binding_size
        .min(limits.max_buffer_size)
}

/// The size in bytes of a field's counter, which mirrors `Counter` in `sparse.wesl`. It holds:
///
/// - how many bricks were given out, and the flags
/// - the first brick of the latest round, and of the part of it that is being written
/// - how far the step read inside and outside its input's surface
/// - padding
const COUNTER_BYTES: u64 = 32;

/// The number of bytes before a field's marks, which mirrors `Marks` in `sparse.wesl`. They hold
/// the number of cells that the surface leaked into in the latest round, and padding.
const MARKS_HEADER_BYTES: u64 = 16;

/// A field, together with how far from its surface it has bricks. Steps take their input and output
/// like this, because a field does not know its own band. [`SparseSdf::banded`] makes one.
#[derive(Clone, Copy, Debug)]
pub struct Banded<'a> {
    /// The field.
    pub field: &'a SparseSdf,
    /// How far from its surface the field has bricks.
    pub band: Band,
}

/// There are more bricks than this GPU can hold in one field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{count} bricks are more than this GPU's largest 3D texture, {side} texels a side, holds")]
pub struct TooManyBricks {
    /// How many bricks there are.
    pub count: u32,
    /// The longest side that a 3D texture can have on this GPU, in texels.
    pub side: u32,
}

/// A field on the GPU: the distance to the nearest surface, at every voxel of a grid.
///
/// Everything in this crate reads or writes one of these. A [`Voxelizer`](crate::Voxelizer) makes
/// the first from a mesh, each step reads one and writes the next, and the app draws the last.
///
/// It is called sparse because only the cells near the surface have a value for every voxel, in a
/// brick. The others only have values at their corners. The page of `sparse` in
/// [`distill_script::shaders`] explains how this works.
///
/// The number of bricks that there is room for is set when the field is created, but how many are
/// needed is only known once it has been written. If there were too few, the field has gaps near
/// its surface. [`FieldFlags`](crate::FieldFlags) tells whether this happened. The work then has to
/// be repeated with a larger [`capacity`](Self::set_capacity).
pub struct SparseSdf {
    grid: SdfGrid,
    grid_uniform: wgpu::Buffer,
    /// The field at the corners of the cells, in voxels. There are `cells + 1` corners along
    /// each axis, with x changing fastest.
    coarse: wgpu::Buffer,
    /// The brick of each cell, or a marker for none.
    table: wgpu::Buffer,
    /// The cell of each brick. There is room for as many bricks as there are cells.
    brick_cells: wgpu::Buffer,
    /// How many bricks were given out, which can be more than the pool holds, and the flags of
    /// the step that wrote the field: see [`FieldFlags`].
    counter: wgpu::Buffer,
    /// The number of workgroups for an indirect dispatch over the bricks in the pool.
    dispatch: wgpu::Buffer,
    /// The cells that the surface leaked into while a step wrote the field, and how many there
    /// are: see `Marks` in `sparse.wesl`.
    marks: wgpu::Buffer,
    pool: Pool,
    /// Samples the pool with linear interpolation, always within a single brick.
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

/// The pool of bricks: a 3D texture used as an atlas, in which each brick takes [`BRICK_SIDE`]³
/// texels.
struct Pool {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    /// The number of bricks that the pool holds. This is at least as many as were asked for,
    /// because an atlas consists of whole rows.
    capacity: u32,
    /// The number of bricks that were asked for.
    asked: u32,
}

impl SparseSdf {
    /// Creates a field on `grid` with room for `capacity` bricks. It holds nothing until something
    /// writes it.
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
        // These buffers are copied to be read back, or are written from the CPU.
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

    /// Copies `field` from the CPU to the GPU, with just enough room for its bricks.
    pub fn upload(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        field: &SparseField,
    ) -> Result<Self, TooManyBricks> {
        let grid = field.grid();
        let count = u32::try_from(field.brick_count()).expect("fewer bricks than cells");
        let sdf = Self::new(device, &grid, count)?;
        // Convert to voxels and round to half floats, as the GPU's own fields are.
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
            &crate::format::sdf_texels(&grid, &texels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(n.x * crate::format::SDF_TEXEL_BYTES),
                rows_per_image: Some(n.y),
            },
            size,
        );
        Ok(sdf)
    }

    /// This field, for a step to read or write. `band` is how far from its surface it has bricks,
    /// or how far it should have them.
    pub fn banded(&self, band: Band) -> Banded<'_> {
        Banded { field: self, band }
    }

    /// Where the voxels are.
    pub fn grid(&self) -> &SdfGrid {
        &self.grid
    }

    /// How many bricks there is room for.
    pub fn capacity(&self) -> u32 {
        self.pool.capacity
    }

    /// How many bricks room was asked for. [`Self::capacity`] can be larger, because it is rounded
    /// up. Compare this number to tell whether a field is as large as a newly created one would be,
    /// and can be used again.
    pub fn asked_capacity(&self) -> u32 {
        self.pool.asked
    }

    /// How much GPU memory the room for bricks takes, in bytes.
    pub fn pool_bytes(&self) -> u64 {
        let size = self.pool.texture.size();
        u64::from(size.width)
            * u64::from(size.height)
            * u64::from(size.depth_or_array_layers)
            * u64::from(crate::format::SDF_TEXEL_BYTES)
    }

    /// Makes room for `capacity` bricks. The bricks that the field had are lost.
    pub fn set_capacity(
        &mut self,
        device: &wgpu::Device,
        capacity: u32,
    ) -> Result<(), TooManyBricks> {
        self.pool = Pool::new(device, capacity)?;
        Ok(())
    }

    /// Records reading back how many bricks the field needed. Do this after the work that writes
    /// the field, in the same `encoder`. See [Getting an answer from the
    /// GPU](crate#getting-an-answer-from-the-gpu).
    pub fn record_count(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
    ) -> BrickCount {
        let readback = readback_buffer(device, "distill brick count readback", 4);
        encoder.copy_buffer_to_buffer(&self.counter, 0, &readback, 0, 4);
        BrickCount(Arc::new(WordProbe::new(readback)))
    }

    /// Whether `device` can hold a field on `grid`, and run every kind of step on it. Check this
    /// before creating a field, because a GPU limits how large a single buffer can be.
    pub fn fits(device: &wgpu::Device, grid: &SdfGrid) -> bool {
        let most = most_buffer_bytes(device);
        largest_buffer_bytes(grid) <= most
            && step_scratch::fits(cells(grid), &device.limits(), most)
    }

    /// The most bricks that a field on `device` can have. This depends on the GPU's largest 3D
    /// texture, and on how many bricks every kind of step can work on.
    pub fn most_bricks(device: &wgpu::Device) -> u32 {
        let limits = device.limits();
        let most = limits.max_texture_dimension_3d / BRICK_SIDE;
        let steps = step_scratch::most_bricks(&limits, most_buffer_bytes(device));
        most_asked(steps, most.max(1))
    }

    pub(crate) fn grid_uniform(&self) -> &wgpu::Buffer {
        &self.grid_uniform
    }

    /// The values at the corners of the cells, which shaders bind as `field_coarse`.
    ///
    /// This, [`Self::table`], [`Self::pool_view`] and [`Self::sampler`] are for a program that
    /// reads the field in its own shaders, as the app's preview does. See the page of `sparse_field`
    /// in [`distill_script::shaders`].
    pub fn coarse(&self) -> &wgpu::Buffer {
        &self.coarse
    }

    /// Which brick each cell has, which shaders bind as `field_table`.
    pub fn table(&self) -> &wgpu::Buffer {
        &self.table
    }

    /// How the bricks are sampled, which shaders bind as `field_sampler`.
    pub fn sampler(&self) -> &wgpu::Sampler {
        &self.sampler
    }

    pub(crate) fn brick_cells(&self) -> &wgpu::Buffer {
        &self.brick_cells
    }

    /// What the step that wrote the field noted down: how many bricks it needed, and its
    /// [`FieldFlags`](crate::FieldFlags). To read this for several steps, use a
    /// [`BrickTally`](crate::BrickTally).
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

    /// The bricks, which shaders bind as `field_pool`.
    pub fn pool_view(&self) -> &wgpu::TextureView {
        &self.pool.view
    }

    /// The layout of the bind group that [`Self::read_group`] creates, which is group 0 of
    /// `sparse.wesl`.
    pub(crate) fn read_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        group_layout(
            device,
            "distill sparse field",
            &[uniform(0), read(1), read(2), read_pool(3), sampler(4)],
        )
    }

    /// The bind group through which `sparse.wesl` reads this field. `layout` comes from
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

/// The size of an atlas for `capacity` bricks, in bricks along x, y and z. It has at least one
/// brick, and at most `most` along any axis. It uses as few layers as possible, then as few rows
/// in each layer, then as few bricks in each row. It therefore holds less than one row more than
/// was asked for.
fn atlas(capacity: u32, most: u32) -> (u32, u32, u32) {
    let capacity = capacity.max(1);
    let deep = capacity.div_ceil(most * most).max(1);
    let down = capacity.div_ceil(most * deep).clamp(1, most);
    let across = capacity.div_ceil(down * deep).clamp(1, most);
    (across, down, deep)
}

/// The most bricks that can be asked of [`atlas`] without it holding more than `capacity`, given
/// that it rounds up. `most` is the number of bricks that fit along an axis.
fn most_asked(capacity: u32, most: u32) -> u32 {
    // Rounding up adds less than one brick for each row.
    let rows = capacity.div_ceil(most) + capacity.div_ceil(most.saturating_mul(most));
    let all = most.saturating_mul(most).saturating_mul(most);
    all.min(capacity.saturating_sub(rows)).max(1)
}

impl Pool {
    /// Creates a pool for at least `capacity` bricks, and at least one. No side of its atlas is
    /// larger than the device's largest 3D texture.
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
        // A browser clears every texture before its first use. Chromium does this on the GPU for
        // textures that can be drawn to, but for all others it copies zeros from the CPU's
        // memory. For a large pool, that takes about 60 ms. It also makes the work that is timed
        // along with it look slow, so that the work after it is cut into needlessly small parts.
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

    /// However many bricks are asked for, up to the most that may be, the atlas is never larger
    /// than the limit.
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

    /// An atlas holds at least what it is asked for, and at most almost one row more. One brick
    /// past a full layer, for example, adds a second layer with a single row, not a whole layer.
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
        // When the module is imported, the field's bindings are renamed, so check them in their
        // own module.
        let sparse = distill_script::shaders::LIBRARY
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
