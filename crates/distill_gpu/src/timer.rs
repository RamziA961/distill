//! How long a compute pass took on the GPU, from timestamps it writes at its start and end.

use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

use crate::ReadbackError;

/// Bytes the two timestamps take.
const SIZE: wgpu::BufferAddress = 2 * wgpu::QUERY_SIZE as wgpu::BufferAddress;

/// Times one compute pass on the GPU, or several. Record the pass with [`Self::writes`], or
/// the passes between [`Self::begin`] and [`Self::end`], then [`Self::resolve`] into the same encoder; once that is submitted, [`Self::start_reading`],
/// and [`Self::took`] answers once the GPU has run it.
pub struct PassTimer {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    read: wgpu::Buffer,
    /// Nanoseconds a timestamp tick lasts.
    period: f32,
    /// Set once `read` is mapped, or failed to be.
    mapped: Arc<OnceLock<Result<(), wgpu::BufferAsyncError>>>,
    /// The time, once read.
    took: OnceLock<Duration>,
}

impl PassTimer {
    /// A timer, or `None` where `device` cannot write timestamps.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: SIZE,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Self {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("distill pass timer"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolved: buffer(
                "distill pass timer resolved",
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            read: buffer(
                "distill pass timer read",
                wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            ),
            period: queue.get_timestamp_period(),
            mapped: Arc::new(OnceLock::new()),
            took: OnceLock::new(),
        })
    }

    /// The timestamps for the pass to time to write.
    pub fn writes(&self) -> wgpu::ComputePassTimestampWrites<'_> {
        wgpu::ComputePassTimestampWrites {
            query_set: &self.queries,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: Some(1),
        }
    }

    /// Records the time the passes after this in `encoder` begin, once those before are done.
    pub fn begin(&self, encoder: &mut wgpu::CommandEncoder) {
        self.stamp(encoder, 0);
    }

    /// Records the time the passes since [`Self::begin`] are done.
    pub fn end(&self, encoder: &mut wgpu::CommandEncoder) {
        self.stamp(encoder, 1);
    }

    /// An empty pass writing timestamp `index`: writing one outside a pass takes a feature
    /// of its own.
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

    /// Records copying the timestamps where they can be read, after the pass.
    pub fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.resolve_query_set(&self.queries, 0..2, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.read, 0, SIZE);
    }

    /// Asks for the timestamps, once what [`Self::resolve`] recorded has been submitted.
    pub fn start_reading(&self) {
        let mapped = self.mapped.clone();
        self.read
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| _ = mapped.set(result));
    }

    /// How long the pass took: `None` until the GPU has run it, then the time, or an error
    /// if the timestamps could not be read.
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
