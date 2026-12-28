//! What the steps of a run found out while they ran. Each step counts the bricks that it needed,
//! notes whether there was room for them, and measures how far from its input's surface it read.
//! The GPU stores this with the field that the step wrote, and it is read back from there.

use std::sync::Arc;

use crate::{ReadbackError, SparseSdf, readback::WordProbe, wgpu_helpers::readback_buffer};

/// How many bricks a field needed, while the answer is on its way from the GPU.
/// [`SparseSdf::record_count`] returns this. If the number is larger than the field's
/// [`capacity`](SparseSdf::capacity), there was not enough room. See [Getting an answer from the
/// GPU](crate#getting-an-answer-from-the-gpu).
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

/// Whether a field came out complete. The step that writes a field sets these.
///
/// A step can run out of room for bricks, or miss a cell that its surface reaches. The field then
/// has gaps, and so may every field that is made from it.
// These mirror the flags in `sparse.wesl`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldFlags(pub u32);

impl FieldFlags {
    /// The step needed more bricks than there was room for.
    pub const OVERFLOWED: u32 = 1;
    /// The surface reaches a cell that got no brick, even after several attempts to give it one.
    /// The field can still be used, and at worst has a hole there. It takes longer to draw, because
    /// a ray cannot skip its empty cells.
    pub const LEAKED: u32 = 4;
    /// This field, or one that an earlier step read, ran out of room, so cells near its surface may
    /// have no brick. The field cannot be read back. Run the steps again with more room.
    pub const NOT_WHOLE: u32 = 8;

    /// Whether [`Self::OVERFLOWED`] is set.
    pub fn overflowed(self) -> bool {
        self.0 & Self::OVERFLOWED != 0
    }

    /// Whether [`Self::LEAKED`] is set.
    pub fn leaked(self) -> bool {
        self.0 & Self::LEAKED != 0
    }

    /// Whether there was room for every brick, in this field and in all those that earlier steps
    /// read.
    pub fn is_whole(self) -> bool {
        self.0 & Self::NOT_WHOLE == 0
    }
}

/// What one step of a run found out. The app uses it to decide whether to run the steps again, with
/// more room for bricks or with a wider [`Band`](crate::Band).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StepCount {
    /// How many bricks the step needed. If this is more than there was room for, the field has
    /// gaps.
    pub bricks: u32,
    /// Whether the field that the step wrote can be relied on.
    pub flags: FieldFlags,
    /// How far from its input's surface the step read.
    pub reads: Reads,
}

/// How far from its input's surface a step read, on the inside and on the outside, in model units.
/// Only values that changed the step's result count.
///
/// This shows how wide the input's [`Band`](crate::Band) has to be. What it means depends on where
/// it comes from:
///
/// - **In a run**, it is zero if the input had a brick everywhere that the step needed one.
///   Otherwise, it is how far from the surface the input should have bricks.
/// - **In a rough look**, it is how much wider the input's band should be than the output's. See
///   [`Band::read_by`](crate::Band::read_by).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reads {
    /// How far into the solid.
    pub inside: f32,
    /// How far out of the solid.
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

/// What the steps of a run found out, while the answer is on its way from the GPU. A [`BrickTally`]
/// makes this. See [Getting an answer from the GPU](crate#getting-an-answer-from-the-gpu).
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

/// Collects what each step of a run finds out.
///
/// The steps of a run take turns writing to the same few fields, and each overwrites what the one
/// before it noted down. This copies the notes after each step, so that none are lost. Call
/// [`Self::record`] after each step, and [`Self::finish`] at the end.
pub struct BrickTally {
    readback: wgpu::Buffer,
    steps: u32,
    recorded: u32,
}

impl BrickTally {
    /// Makes room for at most `steps` steps.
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

    /// Records copying what the step that wrote `field` found out. Call this right after recording
    /// that step, in the same `encoder`.
    pub fn record(&mut self, encoder: &mut wgpu::CommandEncoder, field: &SparseSdf) {
        assert!(
            self.recorded < self.steps,
            "more steps than the tally holds"
        );
        let offset = COUNT_BYTES * u64::from(self.recorded);
        encoder.copy_buffer_to_buffer(field.counter(), 0, &self.readback, offset, COUNT_BYTES);
        self.recorded += 1;
    }

    /// Everything that was collected. Read it once the encoder is submitted.
    pub fn finish(self) -> StepCounts {
        StepCounts(Arc::new(WordProbe::new(self.readback)))
    }
}

/// How many bytes of a field's counter a tally copies: the count, the flags, the two words
/// between them, and how far the step read.
const COUNT_BYTES: u64 = 24;
