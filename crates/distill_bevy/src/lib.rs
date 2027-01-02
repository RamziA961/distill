//! Connects distill to Bevy: it keeps the field of each model up to date, and draws it.
//!
//! `distill_gpu` can turn a mesh into a field and run scripts on it, but only when told to. This
//! crate decides when. It notices that a mesh, a script or a value has changed, runs what is needed
//! on the GPU a little at a time so that the app stays responsive, and shows the result. The app
//! itself, with its windows and files, is built on top of it.
//!
//! # Showing a model
//!
//! Add [`DistillPlugins`] to an app, and spawn an entity with a mesh and a pipeline. The plugins do
//! the rest:
//!
//! ```no_run
//! use bevy::prelude::*;
//! use distill_bevy::{
//!     BvhTargetMarker, Pipeline, PipelineStep, ScriptSource, SdfPipeline, VoxelizeTargetMarker,
//! };
//!
//! fn show(
//!     mut commands: Commands,
//!     mut meshes: ResMut<Assets<Mesh>>,
//!     mut scripts: ResMut<Assets<ScriptSource>>,
//!     mut pipelines: ResMut<Assets<Pipeline>>,
//! ) {
//!     // A pipeline with one step, which makes the model a little thicker.
//!     let thicker = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.05; }";
//!     let step = PipelineStep::new(scripts.add(ScriptSource::new(thicker)));
//!     let pipeline = pipelines.add(Pipeline { steps: vec![step] });
//!
//!     commands.spawn((
//!         Mesh3d(meshes.add(Torus::default())),
//!         BvhTargetMarker,
//!         VoxelizeTargetMarker,
//!         SdfPipeline::new(pipeline),
//!     ));
//! }
//! ```
//!
//! # What happens to it
//!
//! 1. **The mesh is prepared.** Its triangles are sorted into a tree, which the entity gets as its
//!    [`FieldSource`]. For an object with no mesh, the app adds a blank one itself.
//! 2. **The grid is chosen.** The steps can make the model larger, so they are first run very
//!    roughly to see how far the result reaches. [`GridRoom`] holds what was found.
//! 3. **The mesh becomes a field**, the entity's [`VoxelizedSdf`].
//! 4. **The steps run**, one after another. The result is the entity's [`SdfData`], which
//!    everything else reads: the preview, the measurements and the exports.
//! 5. **The preview draws it**, by following a ray through the field for each pixel.
//!
//! If a script or a value changes, usually only the steps run again. The mesh is only voxelized
//! again if the grid has to change too. [`PipelineStatus`] says whether all is done, and why a step
//! could not run. Until it is done, [`CurrentWork`] says what is being worked on.
//!
//! # Words used here
//!
//! - **Main world and render world**: Bevy keeps two sets of entities, so that it can draw one
//!   frame while it prepares the next. What the user changes is in the main world. The work on the
//!   GPU is recorded in the render world, which holds the fields as [`SparseFields`]. The main
//!   world has a [`FieldHandle`] to each.
//! - **Voxelizing**: turning a mesh into a field.
//! - **Brick**: the values of 8 × 8 × 8 voxels near the surface. Most of a field's memory goes to
//!   these, so the [`BrickBudget`] limits how many there can be.
//! - **Rough look**: a quick run of the steps on a coarse grid, to choose the grid for the real
//!   run.
//! - **Settled**: everything that was asked for is done, and what is shown is up to date.
//!
//! # Where to find things
//!
//! - **The model**: [`SdfPipeline`], [`Pipeline`] and [`PipelineStep`] say what to compute.
//!   [`SdfData`] is the result, and can be copied to the CPU.
//! - **Scripts**: [`ScriptSource`] is a script's text, and [`ScriptModules`] are what several scripts
//!   share. [`Scripts`] says whether each compiles.
//! - **How fine and how large**: [`VoxelResolution`], [`BrickBudget`], and [`Coarsened`] if they do
//!   not fit together.
//! - **The preview**: [`PreviewView`] chooses what it shows, and [`SectionView`] cuts the model
//!   open. [`shaders`] explains how it is drawn.

use bevy::{app::PluginGroupBuilder, prelude::*};

mod bvh;
mod exact;
mod gpu;
mod pipeline;
mod preview;
mod script;
mod sdf;
#[cfg(test)]
mod shader_tests;
#[cfg(doc)]
pub mod shaders;
mod source;
mod steps;
mod voxelization;

pub use bvh::BvhTargetMarker;
pub use exact::{ExactMesher, NotExact};
pub use gpu::support::FieldsUnavailable;
pub use pipeline::{
    CurrentWork, Pipeline, PipelineStatus, PipelineStep, SdfPipeline, StepError, StepKind, Work,
};
pub use preview::{
    GridOutline, PreviewSystems, PreviewView, RaymarchMaterial, RaymarchRenderTarget,
    SECTION_CONTOUR_VOXELS, SECTION_INSIDE_COLOR, SECTION_OUTSIDE_COLOR, SIGN_EDGE_COLOR,
    SIGN_SCALE_VOXELS, SIGN_THICK_COLOR, SIGN_THIN_COLOR, STEP_COUNT_SCALE, SectionAxis,
    SectionPlane, SectionView, SurfaceColor, ThinWalls,
};
pub use script::{CompiledScript, SCRIPT_EXTENSION, ScriptModules, ScriptSource, Scripts};
pub use sdf::{FieldAt, FieldHandle, FieldId, SdfData, SparseFields};
pub use source::FieldSource;
pub use voxelization::{
    BRICK_BYTES, BrickBudget, Coarsened, FACE_NAMES, GridRoom, MeshBand, Sides, VoxelResolution,
    VoxelizeTargetMarker, VoxelizedSdf,
};

use bvh::BvhPlugin;
use gpu::support::GpuSupportPlugin;
use pipeline::PipelinePlugin;
use preview::PreviewPlugin;
use script::ScriptPlugin;
use voxelization::VoxelizationPlugin;

/// Everything in this crate. Add this to an app, after Bevy's own plugins.
pub struct DistillPlugins;

impl PluginGroup for DistillPlugins {
    fn build(self) -> PluginGroupBuilder {
        PluginGroupBuilder::start::<Self>()
            .add(GpuSupportPlugin)
            .add(BvhPlugin)
            .add(VoxelizationPlugin)
            .add(ScriptPlugin)
            .add(PipelinePlugin)
            .add(PreviewPlugin)
    }
}
