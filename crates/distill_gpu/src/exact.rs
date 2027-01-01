//! Tells the exact distance to a model's surface at any point, by asking the scripts themselves.
//!
//! Running the steps on a grid only gives the distance at the voxels, and each step rounds off a
//! little of what it reads between them. Here the steps run at the very points that are asked for.
//! [`exact_mesh`] makes a mesh with sharp edges from that.
//!
//! The scripts are the same ones, and each is compiled by itself. They run one after another over a
//! whole list of points: see `step`. A script that reads its input somewhere else as well, like one
//! that asks which way the surface faces, first writes down where. The steps before it then run at
//! all those points: see `asking`. This way no step is compiled more than once, however often the
//! ones after it need it.
//!
//! What it costs is running time. If three steps in a row each read 33 points, the first one runs
//! 36,000 times for each distance.

mod asking;
mod pace;
mod points;
mod runner;
mod step;

use distill_core::{Distances, Field, SdfGrid, SparseField, TriangleMesh, exact_mesh};
use distill_script::{Script, ScriptValues};
use glam::Vec3;

use crate::{ReadbackError, ScriptBuildError};
use points::PointBuffers;
use runner::Runner;
use step::{Step, run_all};

const LABEL: &str = "distill exact";

/// The most points that are copied to the GPU at once.
const POINTS_AT_ONCE: usize = 1 << 20;

/// The exact surface of a model that starts without a mesh, and whose steps are all scripts.
///
/// Build it with [`Self::new`] for the steps as they are, and make a mesh with [`Self::mesh`], or
/// ask for distances with [`Distances::at`]. Both wait for the GPU many times. On a desktop, that holds
/// up the thread, so never run them on the one that draws. In a browser, the page goes on drawing
/// while they wait. They pause after each wait, so they can be stopped by dropping them.
pub struct ExactSurface {
    runner: Runner,
    steps: Vec<Step>,
    points: PointBuffers,
}

impl ExactSurface {
    /// Compiles `steps`, which are given in the order in which they run. `grid` is the one that they
    /// ran on, as scripts can ask for the size of its voxels. `blank` is the distance that the first
    /// step gets everywhere.
    ///
    /// # Errors
    ///
    /// If the GPU refuses a script. This should not happen, because they are checked before.
    pub async fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        steps: &[(&Script, &ScriptValues)],
        grid: &SdfGrid,
        blank: f32,
    ) -> Result<Self, ScriptBuildError> {
        let runner = Runner::new(device, queue, grid, blank).await?;
        let asking = steps.iter().filter(|(script, _)| script.reads_elsewhere());
        let sharing = asking.count() as u32;
        let mut built = Vec::with_capacity(steps.len());
        for (script, values) in steps {
            built.push(Step::new(&runner, sharing, script, values).await?);
        }
        Ok(Self {
            points: PointBuffers::new(device, POINTS_AT_ONCE as u32),
            runner,
            steps: built,
        })
    }

    /// Makes a mesh of the surface, with sharp edges. `field` is the result of the steps, read back
    /// from the GPU. It says which cells the surface passes through.
    pub async fn mesh(&mut self, field: &SparseField) -> Result<TriangleMesh, ReadbackError> {
        exact_mesh(&Field::sparse(field), self).await
    }
}

impl Distances for ExactSurface {
    type Error = ReadbackError;

    async fn at(&mut self, points: &[Vec3]) -> Result<Vec<f32>, ReadbackError> {
        let mut distances = Vec::with_capacity(points.len());
        for points in points.chunks(POINTS_AT_ONCE) {
            let count = points.len() as u32;
            self.points.write(&self.runner.queue, points);
            run_all(&self.runner, &mut self.steps, &self.points, count).await?;
            distances.extend(self.points.read(&self.runner, count).await?);
        }
        Ok(distances)
    }
}
