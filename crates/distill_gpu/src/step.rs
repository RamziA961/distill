//! Runs a script on the GPU as a step, which reads one sparse field and writes another. It can
//! also take a rough look at what a script makes. See `step.wesl` and `script_entry.wesl`.

use crate::{
    Band, Banded, Building, Script, ScriptValues, SparseSdf,
    shaders::{self, ShaderError},
    sparse,
    step_work::{Bricks, Dispatch, Over, StepWork},
    wgpu_helpers::{
        buffer_group, filled_buffer, group, group_layout, pipeline, pipeline_layout, read,
        read_write, shader, uniform, uniform_buffer, write_pool,
    },
};

/// Must match `@workgroup_size` of `distill_script_corners` in `script_entry.wesl`, and of
/// `choose` in `step.wesl`.
const WORKGROUP_SIZE: u32 = 4;

/// A script built for the GPU, with values for its parameters. A [`StepRunner`] can run it on
/// any grid.
#[derive(Clone)]
pub struct ScriptStep {
    corners: wgpu::ComputePipeline,
    bricks: wgpu::ComputePipeline,
    values: ScriptValues,
}

impl ScriptStep {
    /// Builds `script` to run on `runner` with `values`.
    pub fn new(
        device: &wgpu::Device,
        runner: &StepRunner,
        script: &Script,
        values: ScriptValues,
    ) -> Building<Self> {
        let entry_points = ["distill_script_corners", "distill_script_bricks"];
        build(device, runner, script, values, entry_points).map(|([corners, bricks], values)| {
            Self {
                corners,
                bricks,
                values,
            }
        })
    }

    /// This step with other `values`, which must be able to share its pipelines: see
    /// [`ScriptValues::share_pipelines`].
    pub fn with_values(&self, values: ScriptValues) -> Self {
        debug_assert!(self.values.share_pipelines(&values));
        Self {
            values,
            ..self.clone()
        }
    }
}

/// A script built for the GPU, with values for its parameters, for a rough look at what it
/// makes. It only computes the corners of the cells, and records how far from its input's
/// surface it reads: see [`StepRunner::corners_work`].
#[derive(Clone)]
pub struct LookStep {
    look: wgpu::ComputePipeline,
    values: ScriptValues,
}

impl LookStep {
    /// Builds `script` for a rough look on `runner`, with `values`.
    pub fn new(
        device: &wgpu::Device,
        runner: &StepRunner,
        script: &Script,
        values: ScriptValues,
    ) -> Building<Self> {
        build(device, runner, script, values, ["distill_script_look"])
            .map(|([look], values)| Self { look, values })
    }

    /// This look with other `values`, as for [`ScriptStep::with_values`].
    pub fn with_values(&self, values: ScriptValues) -> Self {
        debug_assert!(self.values.share_pipelines(&values));
        Self {
            values,
            ..self.clone()
        }
    }
}

/// Builds a pipeline for each of `entry_points`, which `script_entry.wesl` adds to every script.
/// Those of `values` that must be constants are built in. The result also keeps `values`.
fn build<const N: usize>(
    device: &wgpu::Device,
    runner: &StepRunner,
    script: &Script,
    values: ScriptValues,
    entry_points: [&str; N],
) -> Building<([wgpu::ComputePipeline; N], ScriptValues)> {
    // The script and its values have been checked, so wgpu should have nothing left to refuse.
    // If it does refuse something, report it here, so that a broken pipeline is not left to fail
    // when it runs.
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let shader = shader(device, "distill script", (*script.shader).clone());
    let constants = values.constants();
    let pipelines = entry_points
        .map(|entry_point| pipeline(device, &runner.layout, &shader, entry_point, &constants));
    drop(constants);
    Building::new((pipelines, values), scope)
}

/// Runs script steps from one sparse field into another: see `script.wesl` and `step.wesl`.
/// Steps are built for it with [`ScriptStep::new`].
pub struct StepRunner {
    read_layout: wgpu::BindGroupLayout,
    write_layout: wgpu::BindGroupLayout,
    dispatch_layout: wgpu::BindGroupLayout,
    propagate_layout: wgpu::BindGroupLayout,
    marks_layout: wgpu::BindGroupLayout,
    /// The layout of the passes that run the script or choose bricks. They bind the input to
    /// read, the output to write, and then the output's marks, the bands and the script's
    /// values.
    layout: wgpu::PipelineLayout,
    choose: wgpu::ComputePipeline,
    count_bricks: wgpu::ComputePipeline,
    begin_round: wgpu::ComputePipeline,
    choose_marked: wgpu::ComputePipeline,
    arguments: wgpu::ComputePipeline,
    leaks: wgpu::ComputePipeline,
    propagate: wgpu::ComputePipeline,
}

/// How many further rounds a step gets, after the first, to give bricks to cells that its
/// surface leaked into. A round with nothing to do dispatches no bricks, and only costs a check
/// of the bricks' faces.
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
                uniform(5),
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
            count_bricks: pipeline("count_bricks", &script),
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

    /// Plans the work that runs `step` from `input` into `output`, which must be on the same
    /// grid. It has these parts, which all run on the GPU:
    ///
    /// 1. Run the script at every corner of the cells.
    /// 2. Give a brick to each cell where the output may come within its band.
    /// 3. Run the script at every voxel of the bricks that fit in the pool.
    /// 4. Repeat for the cells that the surface leaked into, for a number of rounds.
    pub fn work(
        &self,
        device: &wgpu::Device,
        step: &ScriptStep,
        input: Banded,
        output: Banded,
    ) -> StepWork {
        // If the input is exact everywhere, no value read from it can be off.
        let nudge = if input.band == Band::EVERYWHERE {
            0.0
        } else {
            interpolation_error(input.field.grid())
        };
        let writer = Writer {
            corners: &step.corners,
            values: Some(&step.values),
            nudge,
            prepare: Vec::new(),
            own: None,
        };
        let bricks = BrickWriter {
            pipeline: &step.bricks,
            items: 1,
        };
        self.write(device, writer, bricks, input, output)
    }

    /// Plans the work in which `writer` writes `output` from `input`. `bricks` writes the values
    /// at every voxel of the latest round of bricks: see [`Self::work`].
    pub(crate) fn write(
        &self,
        device: &wgpu::Device,
        writer: Writer,
        bricks: BrickWriter,
        input: Banded,
        output: Banded,
    ) -> StepWork {
        let ScriptGroups { read, write, marks } =
            self.script_groups(device, writer.values, input, output, writer.nudge);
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

        // This is for the passes that read the input and write the output.
        let dispatch = |pipeline: &wgpu::ComputePipeline, over| {
            let mut groups = vec![(0, read.clone()), (1, write.clone()), (3, marks.clone())];
            groups.extend(writer.own.clone().map(|own| (2, own)));
            Dispatch {
                pipeline: pipeline.clone(),
                groups,
                over,
            }
        };
        let all_bricks = output.capacity().max(1).saturating_mul(bricks.items);
        // A round after the first usually gives out few bricks, but it can give out as many as
        // the pool holds.
        let latest_bricks = || {
            Over::Bricks(Bricks {
                most: output.capacity().max(1),
                items: all_bricks,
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
            dispatch(bricks.pipeline, latest_bricks()),
            leaks(),
        ]);
        for _ in 0..LEAK_ROUNDS {
            dispatches.extend([
                dispatch(&self.begin_round, Over::once()),
                dispatch(&self.choose_marked, over_cells()),
                dispatch(bricks.pipeline, latest_bricks()),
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

    /// The layout of the pipelines of a [`Writer`] that binds a group of its own. `own` is the
    /// layout of that group.
    pub(crate) fn writer_layout(
        &self,
        device: &wgpu::Device,
        own: &wgpu::BindGroupLayout,
    ) -> wgpu::PipelineLayout {
        let (read, write) = (Some(&self.read_layout), Some(&self.write_layout));
        let groups = [read, write, Some(own), Some(&self.marks_layout)];
        pipeline_layout(device, "distill step writer", &groups)
    }

    /// Plans a rough look at what `step` makes from `input`: it writes `output` only at the
    /// corners of the cells, and gives no cell a brick. This is for grids too large for bricks.
    ///
    /// `input` must also hold only corners, as [`crate::Voxelizer::voxelize_corners`] or an
    /// earlier call to this function leaves it. The step reads its input through those corners,
    /// so detail finer than a cell is smoothed out.
    ///
    /// Two results are left in the output's counter:
    ///
    /// - How many bricks a run on this grid would need for the output to hold its band. Detail
    ///   too fine for the corners to show is not counted.
    /// - How far from its input's surface the step reads, counting only reads that matter. A
    ///   [`crate::BrickTally`] reads this back as [`crate::Reads`]. A read matters if changing
    ///   its value by `nudge` changes the result. `nudge` should be the [`interpolation_error`]
    ///   of the grid that the step will run on, which is what a run there uses, or 0 for an
    ///   input that is exact everywhere.
    pub fn corners_work(
        &self,
        device: &wgpu::Device,
        step: &LookStep,
        input: &SparseSdf,
        output: Banded,
        nudge: f32,
    ) -> StepWork {
        let writer = Writer {
            corners: &step.look,
            values: Some(&step.values),
            nudge,
            prepare: Vec::new(),
            own: None,
        };
        self.write_corners(device, writer, input, output)
    }

    /// Plans the work in which `writer` writes `output` from `input`, only at the corners of the
    /// cells: see [`Self::corners_work`].
    pub(crate) fn write_corners(
        &self,
        device: &wgpu::Device,
        writer: Writer,
        input: &SparseSdf,
        output: Banded,
    ) -> StepWork {
        let ScriptGroups { read, write, marks } = self.script_groups(
            device,
            writer.values,
            input.banded(Band::SURFACE),
            output,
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
                pipeline: self.count_bricks.clone(),
                groups,
                over: Over::grid(WORKGROUP_SIZE, cells),
            },
        ]);
        let clear = vec![output.field.counter().clone()];
        StepWork::new("distill step corners", clear, dispatches)
    }

    /// The bind groups for the passes that run a script or choose its bricks. They hold `input`
    /// to read, `output` to write, the output's marks and both bands. They also hold `nudge`, in
    /// model units, which is how much to change values that are read outside the input's bricks,
    /// and the script's `values` and the length of a model unit, if the step is a script.
    fn script_groups(
        &self,
        device: &wgpu::Device,
        values: Option<&ScriptValues>,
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
        // This is padded to 16 bytes, which a uniform buffer may need.
        let nudge = uniform_buffer(device, "distill step read nudge", &[nudge, 0.0, 0.0, 0.0]);
        // These have to be bound even for a step that is not a script, although nothing reads them
        // then.
        let millimetres = values.map_or(0.0, ScriptValues::model_unit);
        let model_unit = [millimetres, 0.0, 0.0, 0.0];
        let model_unit = uniform_buffer(device, "distill step model unit", &model_unit);
        let values = values.map_or_else(|| vec![0; 4], ScriptValues::uniform);
        let values = filled_buffer(
            device,
            "distill step values",
            bytemuck::cast_slice(&values),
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
                    (5, &model_unit),
                ],
            ),
        }
    }
}

/// The most by which a value interpolated from the corners of its cell on `grid` can differ from
/// the field's own value, in model units. This is for a field that changes no faster than a
/// distance. It equals the largest possible distance to the nearest corner, which is half a
/// cell's diagonal.
///
/// A run changes each value that its step reads outside the input's bricks by this much, to see
/// whether the result depends on it.
pub fn interpolation_error(grid: &distill_core::SdfGrid) -> f32 {
    0.5 * 3.0_f32.sqrt() * distill_core::BRICK as f32 * grid.voxel_size
}

/// The part of a step that computes its output at the corners of the cells. It belongs to a
/// script or to a built-in step.
pub(crate) struct Writer<'a> {
    /// Writes the output at every corner of the cells.
    pub(crate) corners: &'a wgpu::ComputePipeline,
    /// The script's values, if the step is a script.
    pub(crate) values: Option<&'a ScriptValues>,
    /// How much to change values that are read outside the input's bricks: see
    /// [`interpolation_error`].
    pub(crate) nudge: f32,
    /// The passes that must run first.
    pub(crate) prepare: Vec<Dispatch>,
    /// A bind group with the results of those passes. The pipelines that write the output bind
    /// it as group 2.
    pub(crate) own: Option<wgpu::BindGroup>,
}

/// The part of a step that writes its output at every voxel of its bricks.
pub(crate) struct BrickWriter<'a> {
    pub(crate) pipeline: &'a wgpu::ComputePipeline,
    /// The work done for each brick, as a multiple of what a light script does: see
    /// [`StepWork`].
    pub(crate) items: u32,
}

/// The bind groups that [`StepRunner::script_groups`] returns.
struct ScriptGroups {
    read: wgpu::BindGroup,
    write: wgpu::BindGroup,
    marks: wgpu::BindGroup,
}
