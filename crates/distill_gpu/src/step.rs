//! Running a script on the GPU as a step: reading one sparse field and writing another, or
//! taking a rough look at what it makes. See `step.wesl` and `script_entry.wesl`.

use crate::{
    Band, Banded, Script, ScriptError, ScriptValues, SparseSdf,
    shaders::{self, ShaderError},
    sparse,
    wgpu_helpers::{
        buffer_group, dispatch_over, filled_buffer, group, group_layout, pipeline, pipeline_layout,
        read, read_write, shader, uniform, uniform_buffer, write_pool,
    },
};

/// Must match `@workgroup_size` of `distill_script_corners` in `script_entry.wesl` and of
/// `choose` in `step.wesl`.
const WORKGROUP_SIZE: u32 = 4;

/// A script built for the GPU, with its parameters' values, ready to run on any grid by a
/// [`StepRunner`].
#[derive(Clone)]
pub struct ScriptStep {
    corners: wgpu::ComputePipeline,
    bricks: wgpu::ComputePipeline,
    values: ScriptValues,
}

impl ScriptStep {
    /// Builds `script` for `runner`, to run with `values`.
    pub fn new(
        device: &wgpu::Device,
        runner: &StepRunner,
        script: &Script,
        values: ScriptValues,
    ) -> Result<Self, ScriptError> {
        let entry_points = ["distill_script_corners", "distill_script_bricks"];
        let [corners, bricks] = build(device, runner, script, &values, entry_points)?;
        Ok(Self {
            corners,
            bricks,
            values,
        })
    }

    /// This step with other `values` of its script, which must share its pipelines: see
    /// [`ScriptValues::share_pipelines`].
    pub fn with_values(&self, values: ScriptValues) -> Self {
        debug_assert!(self.values.share_pipelines(&values));
        Self {
            values,
            ..self.clone()
        }
    }
}

/// A script built for the GPU, with its parameters' values, to take a rough look at what it
/// makes, at cells' corners alone, noting how far from its input's surface it reads: see
/// [`StepRunner::run_corners`].
#[derive(Clone)]
pub struct LookStep {
    look: wgpu::ComputePipeline,
    values: ScriptValues,
}

impl LookStep {
    /// Builds `script` for `runner`, to look at with `values`.
    pub fn new(
        device: &wgpu::Device,
        runner: &StepRunner,
        script: &Script,
        values: ScriptValues,
    ) -> Result<Self, ScriptError> {
        let [look] = build(device, runner, script, &values, ["distill_script_look"])?;
        Ok(Self { look, values })
    }

    /// This look with other `values` of its script, as [`ScriptStep::with_values`].
    pub fn with_values(&self, values: ScriptValues) -> Self {
        debug_assert!(self.values.share_pipelines(&values));
        Self {
            values,
            ..self.clone()
        }
    }
}

/// The pipelines running `script` from each of its `entry_points`, which
/// `script_entry.wesl` adds to every script, with those of `values` that must be built in.
fn build<const N: usize>(
    device: &wgpu::Device,
    runner: &StepRunner,
    script: &Script,
    values: &ScriptValues,
    entry_points: [&str; N],
) -> Result<[wgpu::ComputePipeline; N], ScriptError> {
    // Checking the script and its values should leave nothing for wgpu to refuse, but if it
    // does, report it here rather than leave a broken pipeline to fail when it runs.
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let shader = shader(device, "distill script", script.module.clone());
    let constants = values.constants();
    let pipelines = entry_points
        .map(|entry_point| pipeline(device, &runner.layout, &shader, entry_point, &constants));
    if let Some(error) = futures_lite::future::block_on(scope.pop()) {
        return Err(ScriptError::Pipeline(error.to_string()));
    }
    Ok(pipelines)
}

/// Runs script steps from one sparse field into another: see `script.wesl` and
/// `step.wesl`. Steps are built for it with [`ScriptStep::new`].
pub struct StepRunner {
    read_layout: wgpu::BindGroupLayout,
    write_layout: wgpu::BindGroupLayout,
    dispatch_layout: wgpu::BindGroupLayout,
    propagate_layout: wgpu::BindGroupLayout,
    marks_layout: wgpu::BindGroupLayout,
    /// The layout of the passes that run the script, or choose bricks: the input to read,
    /// the output to write, and the output's marks, the bands and the script's values.
    layout: wgpu::PipelineLayout,
    choose: wgpu::ComputePipeline,
    no_bricks: wgpu::ComputePipeline,
    begin_round: wgpu::ComputePipeline,
    choose_marked: wgpu::ComputePipeline,
    arguments: wgpu::ComputePipeline,
    leaks: wgpu::ComputePipeline,
    propagate: wgpu::ComputePipeline,
}

/// A compute pass in `encoder` with `groups` set, each at its index.
fn begin<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    label: &str,
    groups: &[(u32, &wgpu::BindGroup)],
) -> wgpu::ComputePass<'a> {
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some(label),
        timestamp_writes: None,
    });
    for &(index, group) in groups {
        pass.set_bind_group(index, group, &[]);
    }
    pass
}

/// Rounds of bricks a step gives to cells its surface leaked into, after the first. A
/// round with nothing to do dispatches no bricks, and costs a check of the bricks' faces.
const LEAK_ROUNDS: u32 = 6;

impl StepRunner {
    pub fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        let shader = shader(device, "distill step", shaders::compile(shaders::STEP)?);
        let read_layout = SparseSdf::read_layout(device);
        let write_layout = group_layout(
            device,
            "distill step output",
            &[
                read_write(0),
                read_write(1),
                read_write(2),
                read_write(3),
                write_pool(4),
            ],
        );
        let dispatch_layout = group_layout(device, "distill step dispatch", &[read_write(0)]);
        let propagate_layout = group_layout(device, "distill step input counter", &[read(1)]);
        let marks_layout = group_layout(
            device,
            "distill step marks",
            &[
                read_write(0),
                uniform(1),
                uniform(2),
                uniform(3),
                uniform(4),
            ],
        );

        let (read, write) = (Some(&read_layout), Some(&write_layout));
        let marks = Some(&marks_layout);
        let layout = |groups: &[_]| pipeline_layout(device, "distill step", groups);
        let script = layout(&[read, write, None, marks]);
        let arguments = layout(&[None, write, Some(&dispatch_layout)]);
        let leaks = layout(&[read, None, None, marks]);
        let propagate = layout(&[None, write, Some(&propagate_layout), marks]);

        let pipeline = |entry_point, layout| pipeline(device, layout, &shader, entry_point, &[]);
        Ok(Self {
            choose: pipeline("choose", &script),
            no_bricks: pipeline("no_bricks", &script),
            begin_round: pipeline("begin_round", &script),
            choose_marked: pipeline("choose_marked", &script),
            arguments: pipeline("arguments", &arguments),
            leaks: pipeline("leaks", &leaks),
            propagate: pipeline("propagate", &propagate),
            read_layout,
            write_layout,
            dispatch_layout,
            propagate_layout,
            marks_layout,
            layout: script,
        })
    }

    /// Records the pass running `step` from `input` into `output`, two fields on the same
    /// grid: the script at every corner, the cells where the output may come within its
    /// band given bricks, and the script at every voxel of those the pool holds; then
    /// rounds giving bricks to cells the surface leaked into, all on the GPU.
    pub fn run(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        step: &ScriptStep,
        input: Banded,
        output: Banded,
    ) {
        let grid = input.field.grid();
        // Nothing read from an input exact everywhere can be off.
        let nudge = if input.band == Band::EVERYWHERE {
            0.0
        } else {
            interpolation_error(grid)
        };
        let writer = Writer {
            corners: &step.corners,
            values: step.values.uniform(),
            nudge,
            prepare: None,
        };
        self.write(device, encoder, &writer, &step.bricks, input, output);
    }

    /// Records the pass in which `writer` writes `output` from `input`, and `bricks` its
    /// values at every voxel of the latest round of bricks given: see [`Self::run`].
    pub(crate) fn write(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        writer: &Writer,
        bricks: &wgpu::ComputePipeline,
        input: Banded,
        output: Banded,
    ) {
        let grid = input.field.grid();
        let ScriptGroups { read, write, marks } =
            self.script_groups(device, &writer.values, input, output, writer.nudge);
        let (input, output) = (input.field, output.field);
        let read_output = output.read_group(device, &self.read_layout);
        let dispatch = buffer_group(
            device,
            "distill step dispatch",
            &self.dispatch_layout,
            &[(0, output.dispatch())],
        );
        let counted = buffer_group(
            device,
            "distill step input counter",
            &self.propagate_layout,
            &[(1, input.counter())],
        );
        let cells = sparse::cells(grid);
        let corners = cells + 1;
        encoder.clear_buffer(output.counter(), 0, None);
        encoder.clear_buffer(output.marks(), 0, None);
        // One pass for the whole step, as wgpu gives each pass command buffers of its own,
        // about 100 KB of GPU memory each, and never frees them. Each dispatch uses only the
        // groups in its pipeline's layout, so one can read the pool another wrote.
        let mut pass = begin(encoder, "distill step", &[(1, &write), (3, &marks)]);
        let own = |pass: &mut wgpu::ComputePass| {
            if let Some((_, group)) = writer.prepare {
                pass.set_bind_group(2, group, &[]);
            }
        };
        let write_bricks = |pass: &mut wgpu::ComputePass| {
            pass.set_pipeline(&self.arguments);
            pass.set_bind_group(2, &dispatch, &[]);
            pass.dispatch_workgroups(1, 1, 1);
            pass.set_pipeline(bricks);
            pass.set_bind_group(0, &read, &[]);
            own(pass);
            pass.dispatch_workgroups_indirect(output.dispatch(), 0);
            pass.set_pipeline(&self.leaks);
            pass.set_bind_group(0, &read_output, &[]);
            dispatch_over(pass, WORKGROUP_SIZE, cells);
        };

        pass.set_bind_group(0, &read, &[]);
        if let Some((prepare, _)) = writer.prepare {
            prepare(&mut pass);
        }
        own(&mut pass);
        pass.set_pipeline(writer.corners);
        dispatch_over(&mut pass, WORKGROUP_SIZE, corners);
        pass.set_pipeline(&self.choose);
        dispatch_over(&mut pass, WORKGROUP_SIZE, cells);
        write_bricks(&mut pass);
        for _ in 0..LEAK_ROUNDS {
            pass.set_bind_group(0, &read, &[]);
            pass.set_pipeline(&self.begin_round);
            pass.dispatch_workgroups(1, 1, 1);
            pass.set_pipeline(&self.choose_marked);
            dispatch_over(&mut pass, WORKGROUP_SIZE, cells);
            write_bricks(&mut pass);
        }
        pass.set_pipeline(&self.propagate);
        pass.set_bind_group(2, &counted, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }

    /// The layout of the pipelines of a [`Writer`] that binds a group of its own, laid out as
    /// `own`.
    pub(crate) fn writer_layout(
        &self,
        device: &wgpu::Device,
        own: &wgpu::BindGroupLayout,
    ) -> wgpu::PipelineLayout {
        let (read, write) = (Some(&self.read_layout), Some(&self.write_layout));
        let groups = [read, write, Some(own), Some(&self.marks_layout)];
        pipeline_layout(device, "distill step writer", &groups)
    }

    /// Records the passes running `step` from `input` into `output` at their cells'
    /// corners alone, giving no cell a brick: a rough look at what the step makes over a
    /// grid too large for bricks, from an input of corners alone, such as
    /// [`crate::Voxelizer::voxelize_corners`] gives or this gave the step before. The
    /// step reads its input through the corners, so detail finer than a cell is smoothed.
    /// How far from its input's surface it reads where that matters is left in the
    /// output's counter, for a [`crate::BrickTally`] to read back as [`crate::Reads`]: what
    /// it reads matters where nudging it by `nudge` moves the result, which should be the
    /// [`interpolation_error`] of the grid the step will run on, as a run there nudges, or 0
    /// for an input exact everywhere.
    pub fn run_corners(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        step: &LookStep,
        input: &SparseSdf,
        output: &SparseSdf,
        nudge: f32,
    ) {
        let writer = Writer {
            corners: &step.look,
            values: step.values.uniform(),
            nudge,
            prepare: None,
        };
        self.write_corners(device, encoder, &writer, input, output);
    }

    /// Records the pass in which `writer` writes `output` from `input` at their cells'
    /// corners alone: see [`Self::run_corners`].
    pub(crate) fn write_corners(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        writer: &Writer,
        input: &SparseSdf,
        output: &SparseSdf,
    ) {
        let grid = input.grid();
        let ScriptGroups { read, write, marks } = self.script_groups(
            device,
            &writer.values,
            input.banded(Band::SURFACE),
            output.banded(Band::SURFACE),
            writer.nudge,
        );
        encoder.clear_buffer(output.counter(), 0, None);
        let mut pass = begin(
            encoder,
            "distill step corners",
            &[(0, &read), (1, &write), (3, &marks)],
        );
        if let Some((prepare, group)) = writer.prepare {
            prepare(&mut pass);
            pass.set_bind_group(2, group, &[]);
        }
        pass.set_pipeline(writer.corners);
        dispatch_over(&mut pass, WORKGROUP_SIZE, sparse::cells(grid) + 1);
        pass.set_pipeline(&self.no_bricks);
        dispatch_over(&mut pass, WORKGROUP_SIZE, sparse::cells(grid));
    }

    /// The groups the passes running a script, or choosing its bricks, bind: `input` to
    /// read, `output` to write, and the output's marks with both bands, how far to nudge
    /// what is read outside the input's bricks, `nudge`, in model units, and the script's
    /// `values`, as [`ScriptValues::uniform`] gives them.
    fn script_groups(
        &self,
        device: &wgpu::Device,
        values: &[u32],
        input: Banded,
        output: Banded,
        nudge: f32,
    ) -> ScriptGroups {
        let band = uniform_buffer(device, "distill step band", &output.band);
        let input_band = uniform_buffer(device, "distill step input band", &input.band);
        let (input, output) = (input.field, output.field);
        debug_assert_eq!(
            input.grid(),
            output.grid(),
            "a step reads and writes one grid"
        );
        // Padded to the 16 bytes a uniform buffer may need to be.
        let nudge = uniform_buffer(device, "distill step read nudge", &[nudge, 0.0, 0.0, 0.0]);
        let values = filled_buffer(
            device,
            "distill step values",
            bytemuck::cast_slice(values),
            wgpu::BufferUsages::UNIFORM,
        );
        ScriptGroups {
            read: input.read_group(device, &self.read_layout),
            write: group(
                device,
                "distill step output",
                &self.write_layout,
                &[
                    (0, output.coarse().as_entire_binding()),
                    (1, output.table().as_entire_binding()),
                    (2, output.brick_cells().as_entire_binding()),
                    (3, output.counter().as_entire_binding()),
                    (4, wgpu::BindingResource::TextureView(output.pool_view())),
                ],
            ),
            marks: buffer_group(
                device,
                "distill step marks",
                &self.marks_layout,
                &[
                    (0, output.marks()),
                    (1, &band),
                    (2, &input_band),
                    (3, &nudge),
                    (4, &values),
                ],
            ),
        }
    }
}

/// How far a value interpolated from its cell's corners on `grid` can lie from the field's
/// own, for a field that changes no faster than a distance, in model units: the distance
/// to its nearest corner, at most half a cell's diagonal. A run nudges each value its step
/// reads outside its input's bricks by this much to see whether the result depends on it.
pub fn interpolation_error(grid: &distill_core::SdfGrid) -> f32 {
    0.5 * 3.0_f32.sqrt() * distill_core::BRICK as f32 * grid.voxel_size
}

/// Records what a [`Writer`] needs worked out first, in the step's pass, the input bound at
/// group 0.
pub(crate) type Prepare<'a> = &'a dyn Fn(&mut wgpu::ComputePass);

/// What works out a step's output: a script, or a step built in.
pub(crate) struct Writer<'a> {
    /// Writes the output at every cell's corners.
    pub(crate) corners: &'a wgpu::ComputePipeline,
    /// The script's values, or zeros, a uniform's worth.
    pub(crate) values: Vec<u32>,
    /// How far to nudge what is read outside the input's bricks: see [`interpolation_error`].
    pub(crate) nudge: f32,
    /// What it needs worked out first, and the group of its own holding that, which the
    /// pipelines writing the output bind at group 2.
    pub(crate) prepare: Option<(Prepare<'a>, &'a wgpu::BindGroup)>,
}

/// What [`StepRunner::script_groups`] gives.
struct ScriptGroups {
    read: wgpu::BindGroup,
    write: wgpu::BindGroup,
    marks: wgpu::BindGroup,
}
