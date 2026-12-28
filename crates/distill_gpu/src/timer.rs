//! Measures how long a compute pass takes on the GPU, using timestamps that are written at its
//! start and end.

use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

use crate::{
    ReadbackError,
    wgpu_helpers::{buffer, readback_buffer},
};

/// The number of bytes that the two timestamps take.
const SIZE: wgpu::BufferAddress = 2 * wgpu::QUERY_SIZE as wgpu::BufferAddress;

/// Measures how long work takes on the GPU. The app uses this to decide how much to do in each
/// frame, so that it stays responsive on a slow GPU as well. To use it:
///
/// 1. Record a single pass with [`Self::writes`], or several passes between [`Self::begin`] and
///    [`Self::end`].
/// 2. Call [`Self::resolve`] with the same encoder, and submit it.
/// 3. Call [`Self::start_reading`].
/// 4. Call [`Self::took`] once a frame until it gives the time.
pub struct PassTimer {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    read: wgpu::Buffer,
    /// The length of one timestamp tick, in nanoseconds.
    period: f32,
    /// Set once `read` is mapped, or once mapping it has failed.
    mapped: Arc<OnceLock<Result<(), wgpu::BufferAsyncError>>>,
    /// The measured time, once it has been read.
    took: OnceLock<Duration>,
}

impl PassTimer {
    /// Creates a timer. Returns `None` if `device` cannot write timestamps.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        Some(Self {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("distill pass timer"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolved: buffer(
                device,
                "distill pass timer resolved",
                SIZE,
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            read: readback_buffer(device, "distill pass timer read", SIZE),
            period: queue.get_timestamp_period(),
            mapped: Arc::new(OnceLock::new()),
            took: OnceLock::new(),
        })
    }

    /// The timestamp writes to give to the pass that is timed.
    pub fn writes(&self) -> wgpu::ComputePassTimestampWrites<'_> {
        wgpu::ComputePassTimestampWrites {
            query_set: &self.queries,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: Some(1),
        }
    }

    /// Records the start time. This is when the passes before it in `encoder` are done, and
    /// those after it begin.
    pub fn begin(&self, encoder: &mut wgpu::CommandEncoder) {
        self.stamp(encoder, 0);
    }

    /// Records the end time, when the passes since [`Self::begin`] are done.
    pub fn end(&self, encoder: &mut wgpu::CommandEncoder) {
        self.stamp(encoder, 1);
    }

    /// Records an empty pass that writes timestamp `index`. Writing a timestamp outside a pass
    /// would need another GPU feature.
    fn stamp(&self, encoder: &mut wgpu::CommandEncoder, index: u32) {
        encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill timestamp"),
            timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                query_set: &self.queries,
                beginning_of_pass_write_index: Some(index),
                end_of_pass_write_index: None,
            }),
        });
    }

    /// Records a copy of the timestamps to a buffer that can be read. Call this after the timed
    /// passes.
    pub fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.resolve_query_set(&self.queries, 0..2, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.read, 0, SIZE);
    }

    /// Starts reading the timestamps. Call this once the encoder given to [`Self::resolve`] is
    /// submitted.
    pub fn start_reading(&self) {
        let mapped = self.mapped.clone();
        self.read
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| _ = mapped.set(result));
    }

    /// How long the passes took. This is `None` until the GPU has run them, and an error if the
    /// timestamps could not be read.
    pub fn took(&self) -> Option<Result<Duration, ReadbackError>> {
        if let Some(&took) = self.took.get() {
            return Some(Ok(took));
        }
        if let Err(error) = self.mapped.get()? {
            return Some(Err(ReadbackError::Map(error.clone())));
        }
        let ticks = match self.read.slice(..).get_mapped_range() {
            Ok(view) => {
                let stamps: &[u64] = bytemuck::cast_slice(&view);
                stamps[1].saturating_sub(stamps[0])
            }
            Err(error) => return Some(Err(ReadbackError::View(error))),
        };
        self.read.unmap();
        let took = Duration::from_nanos((ticks as f64 * f64::from(self.period)) as u64);
        Some(Ok(*self.took.get_or_init(|| took)))
    }
}
