//! Makes a mesh of the exact surface that a pipeline's scripts describe, with sharp edges.
//!
//! The usual mesh, from [`surface_nets()`], only knows the field at the voxels. It rounds off every
//! edge, by about half a voxel. The scripts themselves give the distance at any point, so here they
//! are joined into one function, and the vertices are placed with that. The page of
//! [`shaders::contour`] explains how.
//!
//! A script that reads its input at many points would run the steps before it far too often. The
//! exact function then starts at that script or after it, from the stored result of the steps
//! before: see [`ExactSurface::first_step`].
//!
//! The grid still says which cells the surface passes through, so a detail that is too small for
//! the grid is missing here too.
//!
//! [`surface_nets()`]: distill_core::surface_nets()

mod flips;
mod joined;

use std::sync::Arc;

use distill_core::{Field, SdfGrid, SparseField, SurfaceNet, TriangleMesh};
use futures_lite::future::yield_now;
use glam::{Vec3, Vec4};

use crate::{
    ReadbackError, Script, ScriptValues, SparseSdf,
    compiling::checked_pipelines,
    readback::WordProbe,
    shaders::{self, ShaderError},
    wgpu_helpers::{
        buffer_group, filled_buffer, group_layout, pipeline_layout, read_write, readback_buffer,
        uniform, uniform_buffer,
    },
};

const LABEL: &str = "distill exact";

/// Must match `@workgroup_size` in `contour.wesl`.
const WORKGROUP_SIZE: u32 = 64;

/// The most points that the GPU gets at once. The desktop waits for each submission, and a long
/// pipeline takes a while for every point.
const POINTS_AT_ONCE: usize = 1 << 13;

/// Why the exact surface of a pipeline cannot be used.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ExactError {
    #[error("there are no steps")]
    NoSteps,
    #[error(transparent)]
    Shader(#[from] ShaderError),
    /// The GPU refused the joined scripts.
    #[error("the GPU refused the joined scripts: {0}")]
    Pipeline(String),
}

/// What the first of the joined steps reads.
#[derive(Clone, Debug)]
pub enum ExactStart {
    /// This distance everywhere, as in a model that starts without a mesh.
    Blank(f32),
    /// The stored result of the steps before. The sharp edges that those made are as round as the
    /// grid has them. Nothing may write to this field for as long as it is used here.
    Stored(Arc<SparseSdf>),
}

/// The exact surface of steps that are all scripts.
///
/// Build it with [`Self::new`] for the pipeline as it is, and make a mesh with [`Self::mesh`]. The
/// values of the scripts are built in, so any change needs a new one.
pub struct ExactSurface {
    layout: wgpu::BindGroupLayout,
    place: wgpu::ComputePipeline,
    settle: wgpu::ComputePipeline,
    measure: wgpu::ComputePipeline,
    grid: SdfGrid,
    /// The stored field that the first step reads, if it starts from one.
    stored: Option<wgpu::BindGroup>,
}

impl ExactSurface {
    /// The first of `scripts` that should be joined, counted from 0. Leave out those before it, and
    /// start from their stored result: joining them too would take far too long, because the
    /// scripts after them read their input at many points. This is 0 if all can be joined.
    pub fn first_step(scripts: &[&Script]) -> usize {
        joined::first_step(scripts)
    }

    /// Joins `steps`, in the order in which they run, and compiles them. `grid` is the one that the
    /// steps ran on, and `start` is what the first of them reads. [`Self::first_step`] says which
    /// steps to give.
    ///
    /// # Errors
    ///
    /// If the steps cannot be joined. The usual mesh is then the best there is.
    pub async fn new(
        device: &wgpu::Device,
        steps: &[(&Script, &ScriptValues)],
        grid: &SdfGrid,
        start: &ExactStart,
    ) -> Result<Self, ExactError> {
        let modules = joined::join(steps, grid, start)?;
        let joined = shaders::compile_with(shaders::CONTOUR.source, &modules)?;
        let layout = group_layout(device, LABEL, &[uniform(0), read_write(1)]);
        let (stored_layout, stored) = match start {
            ExactStart::Blank(_) => (None, None),
            ExactStart::Stored(field) => {
                let layout = SparseSdf::read_layout(device);
                let group = field.read_group(device, &layout);
                (Some(layout), Some(group))
            }
        };
        let layouts = [stored_layout.as_ref(), Some(&layout)];
        let pipelines = pipeline_layout(device, LABEL, &layouts);
        let entry_points = ["place", "settle", "measure"];
        let [place, settle, measure] =
            checked_pipelines(device, LABEL, &pipelines, joined, entry_points, &[])
                .await
                .map_err(|error| ExactError::Pipeline(error.to_string()))?;
        Ok(Self {
            layout,
            place,
            settle,
            measure,
            grid: *grid,
            stored,
        })
    }

    /// Makes a mesh of the surface. `field` is the result of the steps, read back from the GPU. It
    /// says which cells the surface passes through.
    ///
    /// This waits for the GPU many times, so run it where waiting is fine, and never on the
    /// thread that draws. It pauses after each wait, so it can be stopped by dropping it.
    pub async fn mesh(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        field: &SparseField,
    ) -> Result<TriangleMesh, ReadbackError> {
        let surface = OnGpu {
            exact: self,
            device,
            queue,
        };
        let mut net = SurfaceNet::new(&Field::sparse(field));
        let sheets = net.sheets().iter().map(|sheet| {
            let lowest = self.grid.voxel_center(sheet.cell);
            lowest.extend(f32::from(sheet.others))
        });
        let placed = surface.run(&self.place, sheets.collect()).await?;
        // Where the grid's surface and the exact one lie on different sides of a voxel, the exact
        // one may not cross the cell's edges. The vertex of the usual mesh is then a good place to
        // start.
        let starts = (placed.iter().zip(&net.positions)).map(|(placed, usual)| {
            if placed.w < 0.0 {
                usual.extend(0.0)
            } else {
                *placed
            }
        });
        let settled = surface.run(&self.settle, starts.collect()).await?;
        net.positions = settled.iter().map(|point| point.truncate()).collect();
        let mut mesh = net.into_mesh();
        flips::follow_edges(&mut mesh, self.grid.voxel_size, &surface).await?;
        Ok(mesh)
    }
}

/// Asks the GPU about an exact surface.
struct OnGpu<'a> {
    exact: &'a ExactSurface,
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
}

impl OnGpu<'_> {
    /// Runs `pipeline` over `points` and waits for what it makes of them.
    async fn run(
        &self,
        pipeline: &wgpu::ComputePipeline,
        points: Vec<Vec4>,
    ) -> Result<Vec<Vec4>, ReadbackError> {
        let voxel = uniform_buffer(self.device, LABEL, &[self.exact.grid.voxel_size.to_bits()]);
        let mut answers = Vec::with_capacity(points.len());
        for part in points.chunks(POINTS_AT_ONCE) {
            let count = part.len() as u32;
            let part: Vec<[f32; 4]> = part.iter().map(|p| p.to_array()).collect();
            let buffer = filled_buffer(
                self.device,
                LABEL,
                bytemuck::cast_slice(&part),
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            );
            let readback = readback_buffer(self.device, LABEL, buffer.size());
            let buffers = [(0, &voxel), (1, &buffer)];
            let group = buffer_group(self.device, LABEL, &self.exact.layout, &buffers);
            let mut encoder = self.device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(pipeline);
                if let Some(stored) = &self.exact.stored {
                    pass.set_bind_group(0, stored, &[]);
                }
                pass.set_bind_group(1, &group, &[]);
                pass.dispatch_workgroups(count.div_ceil(WORKGROUP_SIZE), 1, 1);
            }
            encoder.copy_buffer_to_buffer(&buffer, 0, &readback, 0, buffer.size());
            self.queue.submit([encoder.finish()]);
            let words = WordProbe::new(readback);
            words.start();
            let words = words.wait(self.device)?;
            let points = words.as_chunks().0.iter();
            answers.extend(points.map(|point| Vec4::from_array(point.map(f32::from_bits))));
            yield_now().await;
        }
        Ok(answers)
    }
}

impl flips::Surface for OnGpu<'_> {
    type Error = ReadbackError;

    async fn measure(&self, points: Vec<Vec3>) -> Result<Vec<(Vec3, f32)>, ReadbackError> {
        let points = points.iter().map(|point| point.extend(0.0)).collect();
        let measured = self.run(&self.exact.measure, points).await?;
        Ok((measured.iter().map(|point| (point.truncate(), point.w))).collect())
    }
}
