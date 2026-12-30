//! Lists of points on the GPU, and the distance at each.

use std::ops::Range;

use glam::Vec3;

use super::{LABEL, runner::Runner};
use crate::{
    ReadbackError,
    wgpu_helpers::{buffer, buffer_group, uniform_buffer},
};

/// How many bytes a distance takes.
const DISTANCE: u64 = size_of::<f32>() as u64;

/// Room for a list of points, and for the distance at each.
pub(super) struct PointBuffers {
    pub points: wgpu::Buffer,
    /// The distances after the latest step.
    pub distances: wgpu::Buffer,
    /// Where a step writes, because it cannot write to the distances that it reads.
    results: wgpu::Buffer,
}

impl PointBuffers {
    /// Makes room for `count` points.
    pub fn new(device: &wgpu::Device, count: u32) -> Self {
        let count = u64::from(count);
        let storage = |bytes, usage| {
            let usage = wgpu::BufferUsages::STORAGE | usage;
            buffer(device, LABEL, bytes, usage)
        };
        let (source, target) = (wgpu::BufferUsages::COPY_SRC, wgpu::BufferUsages::COPY_DST);
        Self {
            points: storage(count * size_of::<[f32; 4]>() as u64, target),
            distances: storage(count * DISTANCE, source | target),
            results: storage(count * DISTANCE, source),
        }
    }

    /// Replaces the first points of the list.
    pub fn write(&self, queue: &wgpu::Queue, points: &[Vec3]) {
        let points: Vec<[f32; 4]> = points.iter().map(|p| p.extend(0.0).to_array()).collect();
        queue.write_buffer(&self.points, 0, bytemuck::cast_slice(&points));
    }

    /// What a step needs to run at `part` of a batch of points. The batch starts at the point
    /// `first`. `starts` says that no step has run at them yet.
    pub fn group(
        &self,
        runner: &Runner,
        first: u32,
        part: Range<u32>,
        starts: bool,
    ) -> wgpu::BindGroup {
        let count = part.len() as u32;
        let blank = runner.blank.to_bits();
        // A uniform buffer's size must be a multiple of 16 bytes.
        let part = [first, part.start, count, u32::from(starts), blank, 0, 0, 0];
        let part = uniform_buffer(&runner.device, LABEL, &part);
        let buffers = [
            (0, &part),
            (1, &self.points),
            (2, &self.distances),
            (3, &self.results),
        ];
        buffer_group(&runner.device, LABEL, &runner.points_layout, &buffers)
    }

    /// Makes the results of a step at these points the distances that the next step gets.
    pub fn keep_results(&self, runner: &Runner, first: u32, count: u32) {
        let (start, size) = (u64::from(first) * DISTANCE, u64::from(count) * DISTANCE);
        let mut encoder = runner.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.results, start, &self.distances, start, size);
        runner.queue.submit([encoder.finish()]);
    }

    /// Sets the distance at the first `count` points to `distance`.
    pub fn fill(&self, queue: &wgpu::Queue, count: u32, distance: f32) {
        let distances = vec![distance; count as usize];
        queue.write_buffer(&self.distances, 0, bytemuck::cast_slice(&distances));
    }

    /// The distance at the first `count` points.
    pub async fn read(&self, runner: &Runner, count: u32) -> Result<Vec<f32>, ReadbackError> {
        let encoder = runner.device.create_command_encoder(&Default::default());
        let words = runner.read(encoder, &self.distances, count, None).await?;
        Ok(words.into_iter().map(f32::from_bits).collect())
    }
}
