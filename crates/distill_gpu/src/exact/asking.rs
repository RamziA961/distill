//! Lets a step ask for its input at any points. The comment at the top of `asked_input.wesl`
//! explains how that works on the GPU.

use std::ops::RangeInclusive;

use super::{
    LABEL,
    points::PointBuffers,
    runner::{Runner, dispatch},
};
use crate::{
    PassTimer, ReadbackError,
    wgpu_helpers::{buffer, buffer_group, uniform_buffer},
};

/// How many points all steps together have room to ask for at once. Each takes 44 bytes of memory,
/// so this is about 180 MB.
const ROOM: u32 = 1 << 22;

/// The least and the most room that one step gets. With less, the GPU would get too little to do at
/// once. More would not make it faster.
const ROOM_OF_STEP: RangeInclusive<u32> = 1 << 18..=1 << 21;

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
    /// How many points it can ask for at once.
    room: u32,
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
    /// `sharing` is the number of steps that ask, which share the memory.
    pub fn new(runner: &Runner, sharing: u32) -> Self {
        let room = (ROOM / sharing).clamp(*ROOM_OF_STEP.start(), *ROOM_OF_STEP.end());
        let storage = |bytes, usage| {
            let usage = wgpu::BufferUsages::STORAGE | usage;
            buffer(&runner.device, LABEL, bytes, usage)
        };
        let words = |count: u32| u64::from(count) * size_of::<u32>() as u64;
        let (none, copied) = (
            wgpu::BufferUsages::empty(),
            wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
        );
        let asked = PointBuffers::new(&runner.device, room);
        let asked_for = storage(words(room), none);
        let answers = storage(words(4 * room), none);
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
            room,
            reads_kept: FIRST_READS,
        }
    }

    /// The most points that the step can run at, so that there is room for all that it asks.
    pub fn most_points(&self) -> u32 {
        self.room / self.reads_kept
    }

    /// Forgets what the step has asked for. Call this before it runs.
    pub fn begin(&self, runner: &Runner) {
        let asking = [0, 0, self.reads_kept];
        (runner.queue).write_buffer(&self.asking, 0, bytemuck::cast_slice(&asking));
    }

    /// Submits the work in `encoder`, with which the step is done running, and returns what the step
    /// needs then. `timer` is the one that times it, if any.
    pub async fn needs(
        &self,
        runner: &Runner,
        encoder: wgpu::CommandEncoder,
        timer: Option<&PassTimer>,
    ) -> Result<Needs, ReadbackError> {
        let words = runner.read(encoder, &self.asking, 2, timer).await?;
        Ok(Needs {
            asked: words[0],
            most_reads: words[1],
        })
    }

    /// Stores the answers, once the steps before have run at the first `count` points of the list.
    /// This is little work, so it does not wait for the GPU. The step runs again after it, and that
    /// is waited for.
    pub fn answer(&self, runner: &Runner, count: u32) {
        let size = uniform_buffer(&runner.device, LABEL, &[count, 0, 0, 0]);
        let buffers = [
            (0, &size),
            (1, &self.asked_for),
            (2, &self.asked.distances),
            (3, &self.answers),
        ];
        let group = buffer_group(&runner.device, LABEL, &runner.answers_layout, &buffers);
        let mut encoder = runner.device.create_command_encoder(&Default::default());
        dispatch(&mut encoder, &runner.answer, &[Some(&group)], count);
        runner.queue.submit([encoder.finish()]);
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
            self.reads_kept = needs.most_reads.min(self.room);
        }
        is_short
    }
}
