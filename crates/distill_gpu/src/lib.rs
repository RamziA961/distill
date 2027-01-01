//! Everything that distill computes on the GPU: turning a mesh into a field, running a user's
//! scripts on it, and checking and reading the result.
//!
//! `distill_bevy` uses this crate to run the app's pipelines. The crate does not use Bevy itself,
//! only wgpu, so tests and tools can use it without opening a window.
//!
//! # From a mesh to a result
//!
//! 1. **Make a field.** A [`Voxelizer`] measures how far each point of a grid is from a mesh. For
//!    an object without a mesh, [`BlankFields`] makes an empty field.
//! 2. **Compile a script.** [`Script::compile`] checks what the user wrote and finds its
//!    parameters. This needs no GPU. [`ScriptStep::new`] then builds it for the GPU.
//! 3. **Run it as a step.** A [`StepRunner`] plans a run that reads one field and writes another.
//!    The next step reads what this one wrote. Two steps are built in, because a script cannot do
//!    what they do: [`TrueDistances`] and [`RemoveCrumbs`].
//! 4. **Use the result.** The app draws it straight from the GPU. To export or measure it,
//!    [`read_sparse`] copies it back to the CPU.
//!
//! This cuts the bottom of a mesh flat:
//!
//! ```
//! use distill_core::{Bvh, SdfGrid, SparseField};
//! use distill_gpu::{Band, Script, ScriptStep, SparseSdf, StepRunner, Voxelizer, read_sparse};
//!
//! const FLAT_BASE: &str = "
//!     import distill::sdf::{plane, op_difference};
//!
//!     override height: f32 = 0.0;
//!
//!     fn sdf(p: vec3<f32>, d: f32) -> f32 {
//!         return op_difference(d, plane(p, vec3<f32>(0.0, 1.0, 0.0), height));
//!     }
//! ";
//!
//! async fn flat_base(
//!     device: &wgpu::Device,
//!     queue: &wgpu::Queue,
//!     mesh: &Bvh,
//!     grid: &SdfGrid,
//! ) -> Result<SparseField, Box<dyn std::error::Error>> {
//!     // Make a field from the mesh.
//!     let voxelizer = Voxelizer::new(device).await?;
//!     let (input, bricks) = voxelizer.voxelize(device, queue, mesh, grid, Band::SURFACE)?;
//!
//!     // Compile the script, and give its parameter a value.
//!     let script = Script::compile(FLAT_BASE)?;
//!     let values = script.values(&[("height", 0.5)])?;
//!     let runner = StepRunner::new(device).await?;
//!     let step = ScriptStep::new(device, &runner, &script, values).await?;
//!
//!     // Run it from the mesh's field into a new one with as much room.
//!     let output = SparseSdf::new(device, grid, bricks)?;
//!     let (from, into) = (input.banded(Band::SURFACE), output.banded(Band::SURFACE));
//!     let work = runner.work(device, &step, from, into);
//!     let mut encoder = device.create_command_encoder(&Default::default());
//!     work.record_part(device, &mut encoder, 0..work.items());
//!     queue.submit([encoder.finish()]);
//!
//!     // Copy the result to the CPU.
//!     Ok(read_sparse(device, queue, &output)?)
//! }
//! ```
//!
//! # Words used here
//!
//! - **Field**: the distance to the nearest surface at every point of a grid. It is negative
//!   inside the solid. A [`SparseSdf`] is a field on the GPU.
//! - **Voxel**: one small cube of the grid.
//! - **Cell**: a cube of 8 voxels a side. A field has a value at each corner of every cell.
//! - **Brick**: the values of all the voxels in one cell. Only cells near the surface have one,
//!   which saves a lot of memory. [`shaders::sparse`] explains how this works.
//! - **Pool**: where a field keeps its bricks. Its size is set before a step runs, so it can turn
//!   out to be too small. [`StepCounts`] tells whether it was.
//! - **Band**: how far from the surface a field has bricks. A step that reads further from the
//!   surface needs an input with a wider [`Band`].
//! - **Rough look**: a quick run that only computes the corners of the cells. It shows how far a
//!   pipeline's result reaches, so that the grid can be made to fit.
//!
//! # Where to find things
//!
//! - **Making a field**: [`Voxelizer`], [`BlankFields`] and [`SparseSdf`].
//! - **Scripts and their parameters**: [`Script`], [`Parameter`] and [`ScriptValues`].
//!   [`set_value`] and [`read_parameters`] work on a script's text.
//! - **Running steps**: [`StepRunner`], [`ScriptStep`], [`LookStep`], [`TrueDistances`],
//!   [`RemoveCrumbs`] and [`StepWork`].
//! - **Exporting**: [`ExactSurface`] makes a mesh with sharp edges, by asking the scripts themselves.
//! - **Checking a field**: [`FaceCheck`] and [`ExtentCheck`] tell whether it fits its grid.
//!   [`SteepnessCheck`] tells how far its distances can be trusted. [`StepCounts`] tells what each
//!   step of a run needed.
//! - **The graphics card**: [`check_sdf_format`] tells whether it can hold fields, and
//!   [`card_memory`] how much memory it has and how much is in use.
//! - **The shaders**: [`shaders`] compiles them, and has a page on how each one works.
//!
//! # Getting an answer from the GPU
//!
//! The GPU works on its own while the program goes on, so an answer from it arrives later. The
//! checks all work in the same way:
//!
//! 1. Record the check into a command encoder. This returns a probe, such as a [`FaceProbe`].
//! 2. Submit the encoder, then call the probe's `start`.
//! 3. Call its `poll` once a frame until it gives the answer. It never waits.
//!
//! # Compiling without holding up the app
//!
//! Compiling shaders can take seconds. What needs them, such as a [`Voxelizer`] or a
//! [`ScriptStep`], is therefore made by an `async fn`. On a desktop, run that on another thread than
//! the one that draws, because it does all its work at once. In a browser, the work is done in the
//! background, and the function waits for it.
//!
//! # The version of wgpu
//!
//! It must be the one that Bevy uses, because `distill_bevy` passes Bevy's device, queue and
//! textures straight to this crate.

mod attributes;
mod band;
mod blank;
mod compiling;
mod counts;
mod exact;
mod extent;
mod faces;
mod field_pass;
mod format;
mod memory;
mod modules;
mod parameters;
mod readback;
mod remove_crumbs;
mod script;
pub mod shaders;
mod sparse;
mod steepness;
mod step;
mod step_scratch;
mod step_work;
mod timer;
mod true_distances;
mod value_unit;
mod voxelize;
mod wgpu_helpers;
mod written;

pub use attributes::{Places, start_at};
pub use band::Band;
pub use blank::BlankFields;
pub use counts::{BrickCount, BrickTally, FieldFlags, Reads, StepCount, StepCounts};
pub use exact::ExactSurface;
pub use extent::{CornerExtent, ExtentCheck, ExtentProbe};
pub use faces::{FaceCheck, FaceMinimums, FaceProbe, FaceReport};
pub use format::{SDF_FEATURE, SdfFormatError, check_sdf_format};
pub use memory::{CardMemory, card_memory};
pub use modules::{Modules, check_module_name, with_module_renamed};
pub use parameters::{Limits, Parameter, ParameterType, ScriptValues};
pub use readback::{PendingSparseRead, ReadbackError, read_sparse, start_read_sparse};
pub use remove_crumbs::RemoveCrumbs;
pub use script::{ENTRY_FUNCTION, Script, ScriptError};
pub use sparse::{BRICK_VOXELS, Banded, SparseSdf, TooManyBricks};
pub use steepness::{SteepnessCheck, SteepnessProbe};
pub use step::{LookStep, ScriptStep, StepRunner, interpolation_error};
pub use step_work::StepWork;
pub use timer::PassTimer;
pub use true_distances::TrueDistances;
pub use value_unit::ValueUnit;
pub use voxelize::{BrickChoice, ChosenBricks, Voxelization, VoxelizeError, Voxelizer};
pub use written::{
    SetValueError, changed_values, read_parameters, replace_value, set_unit, set_value,
};
