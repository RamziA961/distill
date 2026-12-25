//! What the steps of a run asked for and found: the bricks each gave out, whether they were
//! enough, and how far it read, read back from the counters of the fields they wrote.

use std::sync::Arc;

use crate::{ReadbackError, SparseSdf, readback::WordProbe, wgpu_helpers::readback_buffer};

/// How many bricks a field's cells asked for, on its way back from the GPU: more than a
/// pool's capacity if it ran out.
#[derive(Clone)]
pub struct BrickCount(pub(crate) Arc<WordProbe>);

impl BrickCount {
    /// Starts reading the count back, once the encoder that wrote it is submitted.
    pub fn start(&self) {
        self.0.start();
    }

    /// The count, once it is back, without waiting.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<u32, ReadbackError>> {
        Some(self.0.poll(device)?.map(|words| words[0]))
    }

    /// Waits for the count. For tests and tools that block.
    pub fn wait(&self, device: &wgpu::Device) -> Result<u32, ReadbackError> {
        self.0.wait(device).map(|words| words[0])
    }
}

/// What a step found as it wrote a field, kept beside the field's brick count: whether its
/// pool ran out, and whether its surface reaches into a cell it gave no brick; and, from
/// the steps before too, whether the field is whole. Mirrors the flags in `sparse.wesl`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldFlags(pub u32);

impl FieldFlags {
    /// The step asked for more bricks than its pool holds.
    pub const OVERFLOWED: u32 = 1;
    /// The step's surface comes within the band of a cell it gave no brick, even after
    /// its rounds of giving bricks to the cells it found so: a march cannot cross its
    /// empty cells in one step, but it is read back, a hole there at worst.
    pub const LEAKED: u32 = 4;
    /// The field, or one a step before read, ran out of bricks: cells near its surface
    /// may have none at all. Not read back until the run is done again with room.
    pub const NOT_WHOLE: u32 = 8;

    pub fn overflowed(self) -> bool {
        self.0 & Self::OVERFLOWED != 0
    }

    pub fn leaked(self) -> bool {
        self.0 & Self::LEAKED != 0
    }

    /// Whether it, and every field a step before read, had bricks for every cell that
    /// asked for one.
    pub fn is_whole(self) -> bool {
        self.0 & Self::NOT_WHOLE == 0
    }
}

/// What one of a run's steps asked for and found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StepCount {
    /// Bricks its cells asked for: more than its pool's capacity if it ran out.
    pub bricks: u32,
    pub flags: FieldFlags,
    /// How far from its input's surface it read where that mattered: see [`Reads`].
    pub reads: Reads,
}

/// How far inside and outside its input's surface a step read where what it read changed
/// its result, in model units.
///
/// In a run, of the values it read outside its input's bricks, at voxels within its
/// output's band: none if its input held all it needed, and otherwise as far as its input
/// should hold values in bricks for it to be exact (see `script.wesl`). In a rough look,
/// how much further from its input's surface it read, near its own, than it was from its
/// own surface: how much further than its output's band its input should hold.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reads {
    pub inside: f32,
    pub outside: f32,
}

impl Reads {
    /// As far as either `self` or `other` reads, each way.
    pub fn max(self, other: Self) -> Self {
        Self {
            inside: self.inside.max(other.inside),
            outside: self.outside.max(other.outside),
        }
    }
}

/// The counts of a run's steps, on their way back from the GPU.
#[derive(Clone)]
pub struct StepCounts(Arc<WordProbe>);

impl StepCounts {
    /// Starts reading them back, once the encoder that wrote them is submitted.
    pub fn start(&self) {
        self.0.start();
    }

    /// The counts, in the order the steps were recorded, once back, without waiting.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<Vec<StepCount>, ReadbackError>> {
        Some(self.0.poll(device)?.map(step_counts))
    }

    /// Waits for the counts. For tests and tools that block.
    pub fn wait(&self, device: &wgpu::Device) -> Result<Vec<StepCount>, ReadbackError> {
        self.0.wait(device).map(step_counts)
    }
}

fn step_counts(words: Vec<u32>) -> Vec<StepCount> {
    let (counts, _) = words.as_chunks::<{ COUNT_BYTES as usize / 4 }>();
    counts
        .iter()
        .map(|&[bricks, flags, _, _, inside, outside]| StepCount {
            bricks,
            flags: FieldFlags(flags),
            reads: Reads {
                inside: f32::from_bits(inside),
                outside: f32::from_bits(outside),
            },
        })
        .collect()
}

/// The bricks and flags each of a run's steps gave, each copied as its step is recorded: a
/// field's counter holds only the count of the step that wrote it last, and a run writes
/// its fields in turn.
pub struct BrickTally {
    readback: wgpu::Buffer,
    steps: u32,
    recorded: u32,
}

impl BrickTally {
    /// A tally for up to `steps` steps.
    pub fn new(device: &wgpu::Device, steps: u32) -> Self {
        let readback = readback_buffer(
            device,
            "distill brick count readback",
            COUNT_BYTES * u64::from(steps.max(1)),
        );
        Self {
            readback,
            steps,
            recorded: 0,
        }
    }

    /// Records copying how many bricks `field`'s cells asked for, its flags and how far its
    /// step read, after the work recorded before it in `encoder`: right after the step
    /// that wrote it.
    pub fn record(&mut self, encoder: &mut wgpu::CommandEncoder, field: &SparseSdf) {
        assert!(
            self.recorded < self.steps,
            "more steps than the tally holds"
        );
        let offset = COUNT_BYTES * u64::from(self.recorded);
        encoder.copy_buffer_to_buffer(field.counter(), 0, &self.readback, offset, COUNT_BYTES);
        self.recorded += 1;
    }

    /// The counts, to read back once the encoder is submitted.
    pub fn finish(self) -> StepCounts {
        StepCounts(Arc::new(WordProbe::new(self.readback)))
    }
}

/// Bytes of a field's counter a tally copies: its count, flags, the two words between and
/// how far its step read.
const COUNT_BYTES: u64 = 24;
