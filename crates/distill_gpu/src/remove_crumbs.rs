//! The built-in step that removes small loose pieces of a model. The comment at the top of
//! `remove_crumbs.wesl` lists the passes and explains the words used here.

use distill_core::SdfGrid;
use distill_script::shaders::ShaderError;

use crate::{
    Banded, SparseSdf, StepRunner, TrueDistances,
    compiling::compile,
    shaders, sparse,
    step::{BrickWriter, Writer},
    step_scratch,
    step_work::{Dispatch, Over, StepWork},
    true_distances::{Points, over_corners},
    wgpu_helpers::{
        buffer, group, group_layout, pipeline, pipeline_layout, read, read_words, read_write,
        shader, uniform, uniform_buffer, words_texture, workgroups, write_words,
    },
};

const LABEL: &str = "distill remove crumbs";

/// Must match `@workgroup_size` in `remove_crumbs.wesl`, for both the passes over cells and the
/// passes over parts.
const CELLS_SIZE: u32 = 4;
const PARTS_SIZE: u32 = 64;

/// The work that a pass over the bricks does for each brick, as a multiple of what a light
/// script does. This is an upper limit.
const BRICK_ITEMS: u32 = 4;

/// The same for the pass that writes the output. It was timed on a large GPU with crumbs near
/// every brick, which is the slowest case.
const WRITE_ITEMS: u32 = 16;

/// A built-in step that removes small pieces that are not attached to the rest of the model.
///
/// A lattice, a pattern or a cut can leave crumbs that touch nothing, and an imported mesh can
/// contain stray parts. A 3D printer would print them in mid-air. This step finds the separate
/// pieces of the model, and removes those that are small next to the largest one.
///
/// It leaves no trace of them: around a removed piece, the field becomes the distance to the
/// surface that remains, so a later step cannot bring the piece back. Everywhere else, the field
/// stays exactly as it was.
///
/// Users add it to their pipeline where it helps. Build it once with [`Self::new`]. For each run,
/// [`Self::work`] plans what the GPU has to do.
///
/// # Limits
///
/// - Distances near a removed piece can be too large, by about a voxel at sharp edges and rarely
///   by two or three. They are not noticeably too small, which would leave a bump when a later
///   step grows the model.
/// - Some dust can stay in a very dusty model. There is room for 16 separate parts in each brick
///   on average. When it runs out, all of a brick counts as one part, so that nothing large is
///   cut apart.
///
/// # How it works
///
/// A script only sees one point at a time, and cannot tell what that point is connected to. That
/// is why this is not a script. See [`shaders::remove_crumbs`] for how it finds the pieces.
pub struct RemoveCrumbs {
    label: wgpu::ComputePipeline,
    cells: wgpu::ComputePipeline,
    link: wgpu::ComputePipeline,
    link_cells: wgpu::ComputePipeline,
    gather: wgpu::ComputePipeline,
    largest: wgpu::ComputePipeline,
    judge: wgpu::ComputePipeline,
    find_apart: wgpu::ComputePipeline,
    tell_corners: wgpu::ComputePipeline,
    corners: wgpu::ComputePipeline,
    bricks: wgpu::ComputePipeline,
    /// Bound by every pass that reads the input.
    read_layout: wgpu::BindGroupLayout,
    /// Bound by the passes that find the pieces and their sizes.
    pieces_layout: wgpu::BindGroupLayout,
    /// Bound by `find_apart`.
    points_layout: wgpu::BindGroupLayout,
    /// Bound by `tell_corners`.
    tell_layout: wgpu::BindGroupLayout,
    /// Bound by the passes that write the output.
    known_layout: wgpu::BindGroupLayout,
}

impl RemoveCrumbs {
    /// Builds the step to run on `runner`.
    pub async fn new(device: &wgpu::Device, runner: &StepRunner) -> Result<Self, ShaderError> {
        let shader = shader(device, LABEL, shaders::compile(shaders::REMOVE_CRUMBS)?);
        let read_layout = SparseSdf::read_layout(device);
        let shared = [read(0), read(1), read_write(2), read_write(3), uniform(7)];
        let with = |own: &[_]| group_layout(device, LABEL, &[&shared, own].concat());
        let pieces_layout = with(&[read_write(4), read_write(8)]);
        let points_layout = with(&[read_write(5), write_words(6), read_write(11)]);
        let tell_layout = with(&[read(9), write_words(10)]);
        let known = [read(0), read_words(1), read_words(2)];
        let known_layout = group_layout(device, LABEL, &known);
        let layout = |own| pipeline_layout(device, LABEL, &[Some(&read_layout), Some(own)]);
        let (pieces, points) = (layout(&pieces_layout), layout(&points_layout));
        let tell = layout(&tell_layout);
        let write = runner.writer_layout(device, &known_layout);
        let pipeline = |entry_point, layout| pipeline(device, layout, &shader, entry_point, &[]);
        let [
            label,
            cells,
            link,
            link_cells,
            gather,
            largest,
            judge,
            find_apart,
            tell_corners,
            corners,
            bricks,
        ] = compile(device, || {
            [
                pipeline("label", &pieces),
                pipeline("cells", &pieces),
                pipeline("link", &pieces),
                pipeline("link_cells", &pieces),
                pipeline("gather", &pieces),
                pipeline("largest", &pieces),
                pipeline("judge", &pieces),
                pipeline("find_apart", &points),
                pipeline("tell_corners", &tell),
                pipeline("corners", &write),
                pipeline("write_bricks", &write),
            ]
        })
        .await;
        Ok(Self {
            label,
            cells,
            link,
            link_cells,
            gather,
            largest,
            judge,
            find_apart,
            tell_corners,
            corners,
            bricks,
            read_layout,
            pieces_layout,
            points_layout,
            tell_layout,
            known_layout,
        })
    }

    /// Plans a run that writes `input` into `output` without its small pieces. Both fields must
    /// be on the same grid. Record the result as you would that of [`StepRunner::work`].
    ///
    /// `least` says which pieces are small, from 0 to 1. A piece is removed if its volume is less
    /// than `least` times that of the largest one. At 0.01, that is less than a hundredth of it,
    /// and at 1, only the largest piece stays.
    ///
    /// `true_distances` is needed because this step shares some of its passes.
    ///
    /// `input` must hold a band as wide as that of `output`, because most of its values are
    /// copied.
    pub fn work(
        &self,
        device: &wgpu::Device,
        runner: &StepRunner,
        true_distances: &TrueDistances,
        least: f32,
        input: Banded,
        output: Banded,
    ) -> StepWork {
        let field = input.field;
        let grid = field.grid();
        let cells = sparse::cells(grid);
        let bricks = field.capacity().max(1);
        let scratch = Scratch::new(device, grid, bricks);
        let own_group = |own: &[(u32, wgpu::BindingResource)], layout, first_brick: u32| {
            let this_pass = uniform_buffer(device, LABEL, &[first_brick, least.to_bits(), 0, 0]);
            let shared = [
                (0, field.brick_cells().as_entire_binding()),
                (1, field.counter().as_entire_binding()),
                (2, scratch.labels.as_entire_binding()),
                (3, scratch.parents.as_entire_binding()),
                (7, this_pass.as_entire_binding()),
            ];
            group(device, LABEL, layout, &[&shared, own].concat())
        };
        let view = wgpu::BindingResource::TextureView;
        let to_tell_pieces = |first| {
            let own = [
                (4, scratch.sizes.as_entire_binding()),
                (8, scratch.rounds.as_entire_binding()),
            ];
            own_group(&own, &self.pieces_layout, first)
        };
        let to_find_points = |first| {
            let own = [
                (5, scratch.kept_found.as_entire_binding()),
                (6, view(&scratch.loose_voxels)),
                (11, scratch.loose_found.as_entire_binding()),
            ];
            own_group(&own, &self.points_layout, first)
        };
        let read = field.read_group(device, &self.read_layout);
        let dispatch = |pipeline: &wgpu::ComputePipeline, group: &wgpu::BindGroup, over| Dispatch {
            pipeline: pipeline.clone(),
            groups: vec![(0, read.clone()), (1, group.clone())],
            over,
        };
        let over_bricks = |pipeline, group: &dyn Fn(u32) -> wgpu::BindGroup| -> Vec<_> {
            Over::batches(bricks, BRICK_ITEMS)
                .map(|(first, over)| dispatch(pipeline, &group(first), over))
                .collect()
        };
        let all = to_tell_pieces(0);
        let over_cells = |pipeline, group| dispatch(pipeline, group, Over::grid(CELLS_SIZE, cells));
        let over_parts = |pipeline| {
            let parts = scratch.parents.size() / 4;
            let groups = workgroups(parts.div_ceil(u64::from(PARTS_SIZE)) as u32);
            // This does far less work than a script does for the 512 voxels of a brick.
            dispatch(
                pipeline,
                &all,
                Over::Workgroups(groups, bricks.div_ceil(16)),
            )
        };

        let mut prepare = over_bricks(&self.label, &to_tell_pieces);
        prepare.push(over_cells(&self.cells, &all));
        prepare.extend(over_bricks(&self.link, &to_tell_pieces));
        prepare.extend([
            over_cells(&self.link_cells, &all),
            over_parts(&self.gather),
            over_parts(&self.largest),
            over_parts(&self.judge),
        ]);
        prepare.extend(over_bricks(&self.find_apart, &to_find_points));
        // The passes over corners are skipped if no piece is loose.
        let if_loose = || Over::Written(scratch.rounds.clone(), over_corners(grid).items());
        let [one, other] = &scratch.points;
        let [loose, kept] = [&scratch.loose_found, &scratch.kept_found].map(|found| Points {
            found,
            each: [one, other],
        });
        // Spread the loose pieces' points first. `tell_corners` then copies them to a texture,
        // and the points of the remaining surface are spread in the same buffers.
        prepare.extend(true_distances.spread_found(device, field, &loose, &if_loose));
        let own = [
            (9, loose.last(field).as_entire_binding()),
            (10, view(&scratch.loose_corners)),
        ];
        let to_tell_corners = own_group(&own, &self.tell_layout, 0);
        prepare.push(dispatch(&self.tell_corners, &to_tell_corners, if_loose()));
        prepare.extend(true_distances.spread_found(device, field, &kept, &if_loose));

        let known = [
            (0, kept.last(field).as_entire_binding()),
            (1, view(&scratch.loose_corners)),
            (2, view(&scratch.loose_voxels)),
        ];
        let writer = Writer {
            corners: &self.corners,
            values: None,
            // How far this step reads need not be checked, because it either copies its input or
            // measures from the surface.
            nudge: 0.0,
            prepare,
            own: Some(group(device, LABEL, &self.known_layout, &known)),
        };
        let bricks = BrickWriter {
            pipeline: &self.bricks,
            items: WRITE_ITEMS,
        };
        runner.write(device, writer, bricks, input, output)
    }
}

/// The buffers and textures that the passes use. Their bindings are described in
/// `remove_crumbs.wesl`.
struct Scratch {
    labels: wgpu::Buffer,
    parents: wgpu::Buffer,
    sizes: wgpu::Buffer,
    kept_found: wgpu::Buffer,
    loose_found: wgpu::Buffer,
    /// The nearest point that each corner knows. Each round of spreading reads one buffer and
    /// writes the other.
    points: [wgpu::Buffer; 2],
    loose_voxels: wgpu::TextureView,
    loose_corners: wgpu::TextureView,
    /// The number of workgroups for the passes over corners. It stays 0 if no piece is loose.
    rounds: wgpu::Buffer,
}

impl Scratch {
    fn new(device: &wgpu::Device, grid: &SdfGrid, bricks: u32) -> Self {
        let cells = sparse::cells(grid);
        let storage = |bytes| buffer(device, LABEL, bytes, wgpu::BufferUsages::STORAGE);
        let words = |count| words_texture(device, LABEL, count);
        let parts = step_scratch::parts(cells, bricks);
        Self {
            labels: storage(step_scratch::label_bytes(bricks)),
            parents: storage(parts * 4),
            sizes: storage(parts * 4),
            kept_found: storage(step_scratch::found_bytes(bricks)),
            loose_found: storage(step_scratch::found_bytes(bricks)),
            points: [(); 2].map(|()| storage(step_scratch::points_bytes(cells))),
            loose_voxels: words(step_scratch::loose_voxel_texels(bricks)),
            loose_corners: words(step_scratch::loose_corner_texels(cells)),
            rounds: buffer(
                device,
                LABEL,
                12,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
            ),
        }
    }
}
