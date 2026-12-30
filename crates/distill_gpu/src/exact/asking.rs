//! Lets a step ask for its input at any points. The comment at the top of `asked_input.wesl`
//! explains how that works on the GPU.

use super::{
    LABEL,
    points::PointBuffers,
    runner::{Runner, dispatch},
};
use crate::{
    ReadbackError,
    wgpu_helpers::{buffer, buffer_group, uniform_buffer},
};

/// The most points that a step can ask for at once. This takes 44 bytes of memory for each, so about
/// 90 MB for each step that asks.
const MOST_ASKED: u32 = 1 << 21;

/// How many reads of a point there is room for at first. Most scripts read less.
const FIRST_READS: u32 = 16;

/// What a step asks with, and the answers that it has got.
pub(super) struct Asking {
    /// The points that it asks for, and the distance at each once the steps before have run there.
    pub asked: PointBuffers,
    asked_for: wgpu::Buffer,
    answers: wgpu::Buffer,
    asking: wgpu::Buffer,
    /// All of this, for the step's shader.
    pub group: wgpu::BindGroup,
    /// How many reads of each point there is room for.
    reads_kept: u32,
}

/// What a step still needs after it has run. By default, this is nothing.
#[derive(Default)]
pub(super) struct Needs {
    /// How many points it has asked for. If there are none, its results are right.
    pub asked: u32,
    /// The most that it has read at one point.
    most_reads: u32,
}

impl Asking {
    pub fn new(runner: &Runner) -> Self {
        let storage = |bytes, usage| {
            let usage = wgpu::BufferUsages::STORAGE | usage;
            buffer(&runner.device, LABEL, bytes, usage)
        };
        let words = |count: u32| u64::from(count) * size_of::<u32>() as u64;
        let (none, copied) = (
            wgpu::BufferUsages::empty(),
            wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
        );
        let asked = PointBuffers::new(&runner.device, MOST_ASKED);
        let asked_for = storage(words(MOST_ASKED), none);
        let answers = storage(words(4 * MOST_ASKED), none);
        let asking = storage(words(3), copied);
        let buffers = [
            (0, &answers),
            (1, &asked.points),
            (2, &asked_for),
            (3, &asking),
        ];
        let group = buffer_group(&runner.device, LABEL, &runner.asking_layout, &buffers);
        Self {
            asked,
            asked_for,
            answers,
            asking,
            group,
            reads_kept: FIRST_READS,
        }
    }

    /// The most points that the step can run at, so that there is room for all that it asks.
    pub fn most_points(&self) -> u32 {
        MOST_ASKED / self.reads_kept
    }

    /// Submits the work in `encoder`, which runs the step, and returns what the step needs then.
    pub async fn needs(
        &self,
        runner: &Runner,
        encoder: wgpu::CommandEncoder,
    ) -> Result<Needs, ReadbackError> {
        // Nothing is asked yet. This is written before the work in `encoder` starts.
        let asking = [0, 0, self.reads_kept];
        (runner.queue).write_buffer(&self.asking, 0, bytemuck::cast_slice(&asking));
        let words = runner.read(encoder, &self.asking, 2).await?;
        Ok(Needs {
            asked: words[0],
            most_reads: words[1],
        })
    }

    /// Stores the answers, once the steps before have run at the first `count` points of the list.
    pub async fn answer(&self, runner: &Runner, count: u32) -> Result<(), ReadbackError> {
        let size = uniform_buffer(&runner.device, LABEL, &[count, 0, 0, 0]);
        let buffers = [
            (0, &size),
            (1, &self.asked.points),
            (2, &self.asked_for),
            (3, &self.asked.distances),
            (4, &self.answers),
        ];
        let group = buffer_group(&runner.device, LABEL, &runner.answers_layout, &buffers);
        let mut encoder = runner.device.create_command_encoder(&Default::default());
        dispatch(&mut encoder, &runner.answer, &[Some(&group)], count);
        runner.submit(encoder).await
    }

    /// Makes room for more reads of each point, if `needs` says that there was too little. Returns
    /// whether it did. The step then has to run again, at fewer points.
    ///
    /// The answers so far are then in the wrong places, but do no harm there. Each says which point
    /// it is for, so it is only used where it is right.
    pub fn make_room(&mut self, needs: &Needs) -> bool {
        let is_short = needs.most_reads > self.reads_kept;
        if is_short {
            // Running on a grid would have taken the GPU forever long before this limit.
            self.reads_kept = needs.most_reads.min(MOST_ASKED);
        }
        is_short
    }
}
