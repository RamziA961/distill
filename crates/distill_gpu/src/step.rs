//! Running a script on the GPU as a step: reading one sparse field and writing another, or
//! taking a rough look at what it makes. See `step.wesl` and `script_entry.wesl`.

use crate::{
    Band, Banded, Script, ScriptError, ScriptValues, SparseSdf,
    shaders::{self, ShaderError},
    sparse,
    step_work::{Bricks, Dispatch, Over, StepWork},
    wgpu_helpers::{
        buffer_group, filled_buffer, group, group_layout, pipeline, pipeline_layout, read,
        read_write, shader, uniform, uniform_buffer, write_pool,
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

/// Rounds of bricks a step gives to cells its surface leaked into, after the first. A
/// round with nothing to do dispatches no bricks, and costs a check of the bricks' faces.
const LEAK_ROUNDS: u32 = 6;

/// How many times fewer bricks each of those rounds is taken to go over than the first.
const FEWER_LEAKED: u32 = 16;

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
        let dispatch_layout = group_layout(
            device,
            "distill step dispatch",
            &[read_write(0), uniform(2)],
        );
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

    /// Records running `step` from `input` into `output`, all at once: see [`Self::work`].
    pub fn run(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        step: &ScriptStep,
        input: Banded,
        output: Banded,
    ) {
        self.work(device, step, input, output)
            .record(device, encoder);
    }

    /// The work running `step` from `input` into `output`, two fields on the same grid: the
    /// script at every corner, the cells where the output may come within its band given
    /// bricks, and the script at every voxel of those the pool holds; then rounds giving
    /// bricks to cells the surface leaked into, all on the GPU.
    pub fn work(
        &self,
        device: &wgpu::Device,
        step: &ScriptStep,
        input: Banded,
        output: Banded,
    ) -> StepWork {
        // Nothing read from an input exact everywhere can be off.
        let nudge = if input.band == Band::EVERYWHERE {
            0.0
        } else {
            interpolation_error(input.field.grid())
        };
        let writer = Writer {
            corners: &step.corners,
            values: step.values.uniform(),
            nudge,
            brick_items: 1,
            prepare: Vec::new(),
            own: None,
        };
        self.write(device, writer, &step.bricks, input, output)
    }

    /// The work in which `writer` writes `output` from `input`, and `bricks` its values at
    /// every voxel of the latest round of bricks given: see [`Self::work`].
    pub(crate) fn write(
        &self,
        device: &wgpu::Device,
        writer: Writer,
        bricks: &wgpu::ComputePipeline,
        input: Banded,
        output: Banded,
    ) -> StepWork {
        let ScriptGroups { read, write, marks } =
            self.script_groups(device, &writer.values, input, output, writer.nudge);
        let (input, output) = (input.field, output.field);
        let read_output = output.read_group(device, &self.read_layout);
        let counted = buffer_group(
            device,
            "distill step input counter",
            &self.propagate_layout,
            &[(1, input.counter())],
        );
        let cells = sparse::cells(input.grid());
        let over_cells = || Over::grid(WORKGROUP_SIZE, cells);

        // What reads the input and writes the output.
        let dispatch = |pipeline: &wgpu::ComputePipeline, over| {
            let mut groups = vec![(0, read.clone()), (1, write.clone()), (3, marks.clone())];
            groups.extend(writer.own.clone().map(|own| (2, own)));
            Dispatch {
                pipeline: pipeline.clone(),
                groups,
                over,
            }
        };
        let all_bricks = output.capacity().max(1).saturating_mul(writer.brick_items);
        let latest_bricks = |items: u32| {
            Over::Bricks(Bricks {
                most: output.capacity().max(1),
                items: items.max(1),
                arguments: self.arguments.clone(),
                groups: vec![(1, write.clone())],
                part_layout: self.dispatch_layout.clone(),
                workgroups: output.dispatch().clone(),
            })
        };
        let leaks = || Dispatch {
            pipeline: self.leaks.clone(),
            groups: vec![(0, read_output.clone()), (3, marks.clone())],
            over: over_cells(),
        };
        let mut dispatches = writer.prepare;
        dispatches.extend([
            dispatch(writer.corners, Over::grid(WORKGROUP_SIZE, cells + 1)),
            dispatch(&self.choose, over_cells()),
            dispatch(bricks, latest_bricks(all_bricks)),
            leaks(),
        ]);
        for _ in 0..LEAK_ROUNDS {
            dispatches.extend([
                dispatch(&self.begin_round, Over::once()),
                dispatch(&self.choose_marked, over_cells()),
                dispatch(bricks, latest_bricks(all_bricks / FEWER_LEAKED)),
                leaks(),
            ]);
        }
        dispatches.push(Dispatch {
            pipeline: self.propagate.clone(),
            groups: vec![(1, write.clone()), (2, counted), (3, marks.clone())],
            over: Over::once(),
        });
        let clear = vec![output.counter().clone(), output.marks().clone()];
        StepWork::new("distill step", clear, dispatches)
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

    /// Records taking a rough look at `step`, all at once: see [`Self::corners_work`].
    pub fn run_corners(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        step: &LookStep,
        input: &SparseSdf,
        output: &SparseSdf,
        nudge: f32,
    ) {
        self.corners_work(device, step, input, output, nudge)
            .record(device, encoder);
    }

    /// The work running `step` from `input` into `output` at their cells'
    /// corners alone, giving no cell a brick: a rough look at what the step makes over a
    /// grid too large for bricks, from an input of corners alone, such as
    /// [`crate::Voxelizer::voxelize_corners`] gives or this gave the step before. The
    /// step reads its input through the corners, so detail finer than a cell is smoothed.
    /// How far from its input's surface it reads where that matters is left in the
    /// output's counter, for a [`crate::BrickTally`] to read back as [`crate::Reads`]: what
    /// it reads matters where nudging it by `nudge` moves the result, which should be the
    /// [`interpolation_error`] of the grid the step will run on, as a run there nudges, or 0
    /// for an input exact everywhere.
    pub fn corners_work(
        &self,
        device: &wgpu::Device,
        step: &LookStep,
        input: &SparseSdf,
        output: &SparseSdf,
        nudge: f32,
    ) -> StepWork {
        let writer = Writer {
            corners: &step.look,
            values: step.values.uniform(),
            nudge,
            brick_items: 1,
            prepare: Vec::new(),
            own: None,
        };
        self.write_corners(device, writer, input, output)
    }

    /// The work in which `writer` writes `output` from `input` at their cells' corners
    /// alone: see [`Self::corners_work`].
    pub(crate) fn write_corners(
        &self,
        device: &wgpu::Device,
        writer: Writer,
        input: &SparseSdf,
        output: &SparseSdf,
    ) -> StepWork {
        let ScriptGroups { read, write, marks } = self.script_groups(
            device,
            &writer.values,
            input.banded(Band::SURFACE),
            output.banded(Band::SURFACE),
            writer.nudge,
        );
        let cells = sparse::cells(input.grid());
        let mut groups = vec![(0, read), (1, write), (3, marks)];
        groups.extend(writer.own.map(|own| (2, own)));
        let mut dispatches = writer.prepare;
        dispatches.extend([
            Dispatch {
                pipeline: writer.corners.clone(),
                groups: groups.clone(),
                over: Over::grid(WORKGROUP_SIZE, cells + 1),
            },
            Dispatch {
                pipeline: self.no_bricks.clone(),
                groups,
                over: Over::grid(WORKGROUP_SIZE, cells),
            },
        ]);
        let clear = vec![output.counter().clone()];
        StepWork::new("distill step corners", clear, dispatches)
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

/// What works out a step's output: a script, or a step built in.
pub(crate) struct Writer<'a> {
    /// Writes the output at every cell's corners.
    pub(crate) corners: &'a wgpu::ComputePipeline,
    /// The script's values, or zeros, a uniform's worth.
    pub(crate) values: Vec<u32>,
    /// How far to nudge what is read outside the input's bricks: see [`interpolation_error`].
    pub(crate) nudge: f32,
    /// How many times a light script's work at a brick its own is: see [`StepWork`].
    pub(crate) brick_items: u32,
    /// What works out what it needs first.
    pub(crate) prepare: Vec<Dispatch>,
    /// The group of its own holding that, which the pipelines writing the output bind at
    /// group 2.
    pub(crate) own: Option<wgpu::BindGroup>,
}

/// What [`StepRunner::script_groups`] gives.
struct ScriptGroups {
    read: wgpu::BindGroup,
    write: wgpu::BindGroup,
    marks: wgpu::BindGroup,
}
