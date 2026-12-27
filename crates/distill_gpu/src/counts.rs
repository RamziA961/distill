//! What the steps of a run needed and found. Each step counts the bricks it gave out, records
//! whether they were enough, and measures how far it read. These counters are stored with the
//! fields that the steps wrote, and are read back from there.

use std::sync::Arc;

use crate::{ReadbackError, SparseSdf, readback::WordProbe, wgpu_helpers::readback_buffer};

/// The number of bricks that a field's cells asked for, while it is read back from the GPU. If
/// the field's pool ran out, the number is larger than the pool.
#[derive(Clone)]
pub struct BrickCount(pub(crate) Arc<WordProbe>);

impl BrickCount {
    /// Starts reading the count back. Call this once the encoder that wrote it is submitted.
    pub fn start(&self) {
        self.0.start();
    }

    /// The count if it has arrived. This does not wait.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<u32, ReadbackError>> {
        Some(self.0.poll(device)?.map(|words| words[0]))
    }

    /// Waits for the count. This is for tests and for tools that can block.
    pub fn wait(&self, device: &wgpu::Device) -> Result<u32, ReadbackError> {
        self.0.wait(device).map(|words| words[0])
    }
}

/// What a step found out while writing a field, stored beside the field's brick count. The flags
/// say whether its pool ran out, whether its surface reaches a cell that got no brick, and
/// whether the field is whole, which also depends on the steps before it. They mirror the flags
/// in `sparse.wesl`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldFlags(pub u32);

impl FieldFlags {
    /// The step asked for more bricks than its pool holds.
    pub const OVERFLOWED: u32 = 1;
    /// The step's surface comes within the band of a cell that got no brick, even after repeated
    /// rounds of giving bricks to such cells. A ray march cannot cross the field's empty cells
    /// in one step. The field can still be read back, and at worst has a hole there.
    pub const LEAKED: u32 = 4;
    /// This field, or one that an earlier step read, ran out of bricks, so cells near its
    /// surface may have none. The field cannot be read back until the run has been repeated with
    /// enough room.
    pub const NOT_WHOLE: u32 = 8;

    pub fn overflowed(self) -> bool {
        self.0 & Self::OVERFLOWED != 0
    }

    pub fn leaked(self) -> bool {
        self.0 & Self::LEAKED != 0
    }

    /// Whether this field, and every field that an earlier step read, had a brick for every cell
    /// that asked for one.
    pub fn is_whole(self) -> bool {
        self.0 & Self::NOT_WHOLE == 0
    }
}

/// What one step of a run needed and found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StepCount {
    /// The number of bricks that the step's cells asked for. If the pool ran out, this is more
    /// than its capacity.
    pub bricks: u32,
    pub flags: FieldFlags,
    /// How far from its input's surface the step read, counting only reads that mattered: see
    /// [`Reads`].
    pub reads: Reads,
}

/// How far from its input's surface a step read, inside and outside, in model units. Only reads
/// that changed the step's result count.
///
/// In a run, this covers the values that the step read outside its input's bricks, at voxels
/// within its output's band. It is zero if the input held everything the step needed. Otherwise,
/// it is how far the input should hold values in bricks for the step to be exact (see
/// `script.wesl`).
///
/// In a rough look, it covers points near the step's own surface. It is how much further the
/// step read from its input's surface than the point was from its own surface. This is how much
/// wider the input's band should be than the output's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reads {
    pub inside: f32,
    pub outside: f32,
}

impl Reads {
    /// The larger of the two distances, on each side.
    pub fn max(self, other: Self) -> Self {
        Self {
            inside: self.inside.max(other.inside),
            outside: self.outside.max(other.outside),
        }
    }
}

/// The counts of a run's steps, while they are read back from the GPU.
#[derive(Clone)]
pub struct StepCounts(Arc<WordProbe>);

impl StepCounts {
    /// Starts reading the counts back. Call this once the encoder that wrote them is submitted.
    pub fn start(&self) {
        self.0.start();
    }

    /// The counts, in the order in which the steps were recorded, if they have arrived. This
    /// does not wait.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<Vec<StepCount>, ReadbackError>> {
        Some(self.0.poll(device)?.map(step_counts))
    }

    /// Waits for the counts. This is for tests and for tools that can block.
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

/// Collects the bricks and flags of each step of a run. They are copied as each step is
/// recorded, because the steps of a run write to the same few fields in turn, and a field's
/// counter only keeps the values of the last step that wrote it.
pub struct BrickTally {
    readback: wgpu::Buffer,
    steps: u32,
    recorded: u32,
}

impl BrickTally {
    /// A tally for at most `steps` steps.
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

    /// Records a copy of `field`'s counter: how many bricks its cells asked for, its flags, and
    /// how far its step read. Call this right after recording the step that writes the field, as
    /// the copy follows the work already in `encoder`.
    pub fn record(&mut self, encoder: &mut wgpu::CommandEncoder, field: &SparseSdf) {
        assert!(
            self.recorded < self.steps,
            "more steps than the tally holds"
        );
        let offset = COUNT_BYTES * u64::from(self.recorded);
        encoder.copy_buffer_to_buffer(field.counter(), 0, &self.readback, offset, COUNT_BYTES);
        self.recorded += 1;
    }

    /// The counts, ready to read back once the encoder is submitted.
    pub fn finish(self) -> StepCounts {
        StepCounts(Arc::new(WordProbe::new(self.readback)))
    }
}

/// How many bytes of a field's counter a tally copies: the count, the flags, the two words
/// between them, and how far the step read.
const COUNT_BYTES: u64 = 24;
