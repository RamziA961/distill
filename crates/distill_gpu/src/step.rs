//! Runs a script on the GPU as a step, which reads one field and writes another. The comments at
//! the top of `step.wesl` and `script_entry.wesl` explain how this works on the GPU.

use crate::{
    Band, Banded, Script, ScriptError, ScriptValues, SparseSdf,
    compiling::compile,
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

/// A script that is ready to run on the GPU, with values for its parameters.
///
/// [`Script::compile`] checks what the user wrote, and this builds it for the GPU, which can take
/// seconds. A [`StepRunner`] then runs it, on any grid and as often as needed. When the user only
/// changes a value, [`Self::with_values`] makes a new step without building anything again.
#[derive(Clone)]
pub struct ScriptStep {
    corners: wgpu::ComputePipeline,
    bricks: wgpu::ComputePipeline,
    values: ScriptValues,
}

impl ScriptStep {
    /// Builds `script` for the GPU, with these `values`. `runner` is what will run it.
    ///
    /// # Errors
    ///
    /// If the GPU refuses the script. This should not happen, because a script is checked before.
    pub async fn new(
        device: &wgpu::Device,
        runner: &StepRunner,
        script: &Script,
        values: ScriptValues,
    ) -> Result<Self, ScriptError> {
        let entry_points = ["distill_script_corners", "distill_script_bricks"];
        let [corners, bricks] = build(device, runner, script, &values, entry_points).await?;
        Ok(Self {
            corners,
            bricks,
            values,
        })
    }

    /// The same step with other `values`, without building it again. This only works for values
    /// that can [share its pipelines](ScriptValues::share_pipelines).
    pub fn with_values(&self, values: ScriptValues) -> Self {
        debug_assert!(self.values.share_pipelines(&values));
        Self {
            values,
            ..self.clone()
        }
    }
}

/// A script that is ready for a rough look, with values for its parameters.
///
/// This is a [`ScriptStep`] that only computes the corners of the cells. It shows how far the
/// script's result reaches, and how far from its input's surface the script reads. The app needs to
/// know both before the real run. [`StepRunner::corners_work`] runs it.
#[derive(Clone)]
pub struct LookStep {
    look: wgpu::ComputePipeline,
    values: ScriptValues,
}

impl LookStep {
    /// Builds `script` for a rough look, as [`ScriptStep::new`] does for a run.
    ///
    /// # Errors
    ///
    /// See [`ScriptStep::new`].
    pub async fn new(
        device: &wgpu::Device,
        runner: &StepRunner,
        script: &Script,
        values: ScriptValues,
    ) -> Result<Self, ScriptError> {
        let [look] = build(device, runner, script, &values, ["distill_script_look"]).await?;
        Ok(Self { look, values })
    }

    /// The same look with other `values`: see [`ScriptStep::with_values`].
    pub fn with_values(&self, values: ScriptValues) -> Self {
        debug_assert!(self.values.share_pipelines(&values));
        Self {
            values,
            ..self.clone()
        }
    }
}

/// Builds a pipeline for each of `entry_points`, which `script_entry.wesl` adds to every script.
/// Those of `values` that must be constants are built in.
async fn build<const N: usize>(
    device: &wgpu::Device,
    runner: &StepRunner,
    script: &Script,
    values: &ScriptValues,
    entry_points: [&str; N],
) -> Result<[wgpu::ComputePipeline; N], ScriptError> {
    // The script and its values have been checked, so wgpu should have nothing left to refuse.
    // If it does refuse something, report it here, so that a broken pipeline is not left to fail
    // when it runs.
    let checked = || device.push_error_scope(wgpu::ErrorFilter::Validation);
    let scope = checked();
    let shader = shader(device, "distill script", (*script.shader).clone());
    let bad_shader = scope.pop();
    let constants = values.constants();
    let (pipelines, bad_pipeline) = compile(device, || {
        let scope = checked();
        let pipelines = entry_points
            .map(|entry_point| pipeline(device, &runner.layout, &shader, entry_point, &constants));
        (pipelines, scope.pop())
    })
    .await;
    match bad_shader.await.or(bad_pipeline.await) {
        Some(error) => Err(ScriptError::Pipeline(error.to_string())),
        None => Ok(pipelines),
    }
}

/// Runs scripts as steps, each of which reads one field and writes another.
///
/// Build it once with [`Self::new`], and use it for every script. [`Self::work`] does not run
/// anything itself: it returns a [`StepWork`], the list of what the GPU has to do, which can be
/// recorded a part at a time.
///
/// A step cannot write to the field that it reads. With two fields, the steps of a pipeline can
/// take turns: the first reads one and writes the other, and the next goes back.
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
    /// Compiles the shader and builds its passes. Do this once.
    pub async fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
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
        let [
            choose,
            count_bricks,
            begin_round,
            choose_marked,
            arguments,
            leaks,
            propagate,
        ] = compile(device, || {
            [
                pipeline("choose", &script),
                pipeline("count_bricks", &script),
                pipeline("begin_round", &script),
                pipeline("choose_marked", &script),
                pipeline("arguments", &arguments),
                pipeline("leaks", &leaks),
                pipeline("propagate", &propagate),
            ]
        })
        .await;
        Ok(Self {
            choose,
            count_bricks,
            begin_round,
            choose_marked,
            arguments,
            leaks,
            propagate,
            read_layout,
            write_layout,
            dispatch_layout,
            propagate_layout,
            marks_layout,
            layout: script,
        })
    }

    /// Plans a run of `step` that reads `input` and writes `output`. Both must be on the same grid.
    /// The GPU then does this:
    ///
    /// 1. Run the script at every corner of the cells.
    /// 2. Give a brick to each cell that the output's surface comes near.
    /// 3. Run the script at every voxel of those bricks.
    /// 4. Look for cells that the surface reaches but that got no brick, and repeat for those.
    ///
    /// If there is not enough room in `output` for all the bricks, the field is left with gaps.
    /// Check this with a [`BrickTally`](crate::BrickTally).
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

    /// Plans a rough look at what `step` makes of `input`. It writes `output` only at the corners
    /// of the cells, and gives no cell a brick, so it is quick even on a very large grid.
    ///
    /// `input` must also have only corners, as [`Voxelizer::voxelize_corners`](crate::Voxelizer) or
    /// an earlier rough look leaves it. Detail finer than a cell is smoothed out.
    ///
    /// A [`BrickTally`](crate::BrickTally) then gives two results:
    ///
    /// - How many bricks a run on this grid would need. Detail that is too fine for the corners to
    ///   show is not counted.
    /// - How far from its input's surface the step reads, as [`Reads`](crate::Reads). Only values
    ///   that matter count, which are those that change the result when they are moved by `nudge`.
    ///
    /// `nudge` should be the [`interpolation_error`] of the grid that the step will run on, or 0 if
    /// the input is exact everywhere.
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

/// How far off a value can be in a cell without a brick, in model units. Such a value is worked out
/// from the corners of the cell, so it can be off by as much as the distance to the nearest corner,
/// which is at most half the cell's diagonal. This is for a field that is no steeper than a real
/// distance.
///
/// A run uses this to find out whether a step needs exact values where its input has no bricks: it
/// changes the values that the step read there by this much, and sees whether the result changes.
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
