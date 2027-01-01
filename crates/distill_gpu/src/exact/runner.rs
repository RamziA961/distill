//! What all steps share when they run at points: the GPU, the layouts of what they are given, and
//! waiting for a result.

use distill_core::SdfGrid;
use futures_lite::future::yield_now;

use super::LABEL;
use crate::{
    PassTimer, ReadbackError, ScriptBuildError,
    arrival::Arrival,
    compiling::checked_pipelines,
    format::GpuSdfGrid,
    readback::WordProbe,
    shaders,
    wgpu_helpers::{
        buffer_group, group_layout, pipeline_layout, read, read_write, readback_buffer, uniform,
        uniform_buffer,
    },
};

/// Must match `@workgroup_size` in `script_points.wesl` and `answers.wesl`.
const WORKGROUP_SIZE: u32 = 64;

pub(super) struct Runner {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// The distance everywhere before the first step.
    pub blank: f32,
    /// The grid, whose size scripts can ask for.
    pub grid: wgpu::BindGroup,
    pub points_layout: wgpu::BindGroupLayout,
    pub asking_layout: wgpu::BindGroupLayout,
    pub values_layout: wgpu::BindGroupLayout,
    pub answers_layout: wgpu::BindGroupLayout,
    grid_layout: wgpu::BindGroupLayout,
    /// Stores the answers to what a step has asked.
    pub answer: wgpu::ComputePipeline,
}

impl Runner {
    pub async fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        grid: &SdfGrid,
        blank: f32,
    ) -> Result<Self, ScriptBuildError> {
        let layout = |entries: &[_]| group_layout(device, LABEL, entries);
        let grid_layout = layout(&[uniform(0)]);
        let points_layout = layout(&[uniform(0), read(1), read(2), read_write(3)]);
        let asking_layout = layout(&[0, 1, 2, 3].map(read_write));
        // These are the bindings that the script has when it runs on a grid.
        let values_layout = layout(&[uniform(4), uniform(5)]);
        let answers_layout = layout(&[uniform(0), read(1), read(2), read_write(3)]);

        let answer_layout = pipeline_layout(device, LABEL, &[Some(&answers_layout)]);
        let answers = shaders::compile(shaders::ANSWERS)?;
        let [answer] =
            checked_pipelines(device, LABEL, &answer_layout, answers, ["main"], &[]).await?;

        let grid = uniform_buffer(device, LABEL, &GpuSdfGrid::from(grid));
        Ok(Self {
            device: device.clone(),
            queue: queue.clone(),
            blank,
            grid: buffer_group(device, LABEL, &grid_layout, &[(0, &grid)]),
            points_layout,
            asking_layout,
            values_layout,
            answers_layout,
            grid_layout,
            answer,
        })
    }

    /// Where a script finds its bindings. Only one that `asks` for its input at other points has
    /// those for asking.
    pub fn script_layout(&self, asks: bool) -> wgpu::PipelineLayout {
        let groups = [
            Some(&self.grid_layout),
            Some(&self.points_layout),
            asks.then_some(&self.asking_layout),
            Some(&self.values_layout),
        ];
        pipeline_layout(&self.device, LABEL, &groups)
    }

    /// Submits the work in `encoder` and waits until it is done. `timer` is the one that times it,
    /// if any.
    pub async fn submit(
        &self,
        encoder: wgpu::CommandEncoder,
        timer: Option<&PassTimer>,
    ) -> Result<(), ReadbackError> {
        self.queue.submit([encoder.finish()]);
        let done = Arrival::new();
        let report = done.clone();
        self.queue.on_submitted_work_done(move || report.set(()));
        self.finish(timer, done.wait(&self.device)).await?;
        Ok(())
    }

    /// Submits the work in `encoder`, waits until it is done, and returns the first `count` words
    /// that `from` then holds. `timer` is the one that times it, if any.
    pub async fn read(
        &self,
        mut encoder: wgpu::CommandEncoder,
        from: &wgpu::Buffer,
        count: u32,
        timer: Option<&PassTimer>,
    ) -> Result<Vec<u32>, ReadbackError> {
        let bytes = u64::from(count) * size_of::<u32>() as u64;
        let copy = readback_buffer(&self.device, LABEL, bytes);
        encoder.copy_buffer_to_buffer(from, 0, &copy, 0, bytes);
        self.queue.submit([encoder.finish()]);
        let words = WordProbe::new(copy);
        words.start();
        self.finish(timer, words.arrived(&self.device)).await
    }

    /// Waits for the `answer` to what was just submitted, and for the time on its `timer`.
    async fn finish<T>(
        &self,
        timer: Option<&PassTimer>,
        answer: impl Future<Output = Result<T, ReadbackError>>,
    ) -> Result<T, ReadbackError> {
        if let Some(timer) = timer {
            timer.start_reading();
        }
        let answer = answer.await?;
        if let Some(timer) = timer {
            timer.wait(&self.device).await?;
        }
        // On a desktop, nothing above has paused, and the work can only be stopped at a pause.
        yield_now().await;
        Ok(answer)
    }
}

/// Records a dispatch of `pipeline` over `count` points. Each of `groups` is bound at its position,
/// and `None` stands for one that the pipeline does not use.
pub(super) fn dispatch(
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::ComputePipeline,
    groups: &[Option<&wgpu::BindGroup>],
    count: u32,
) {
    let mut pass = encoder.begin_compute_pass(&Default::default());
    pass.set_pipeline(pipeline);
    for (index, group) in groups.iter().enumerate() {
        if let Some(group) = group {
            pass.set_bind_group(index as u32, *group, &[]);
        }
    }
    pass.dispatch_workgroups(count.div_ceil(WORKGROUP_SIZE), 1, 1);
}
