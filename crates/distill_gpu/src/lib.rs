//! GPU passes for distill, written against wgpu so they run inside Bevy's render world or
//! on a bare wgpu device (tests, headless tools).
//!
//! The wgpu version must match Bevy's, so that Bevy's device, queue and textures can be
//! passed straight in.

mod depths;
mod extent;
mod faces;
mod field_pass;
mod readback;
mod script;
pub mod shaders;
mod sparse;
mod steepness;
mod timer;
mod voxelize;

pub use depths::{Depths, ReadMap};
pub use extent::{CornerExtent, ExtentCheck, ExtentProbe};
pub use faces::{FaceCheck, FaceMinimums, FaceProbe, FaceReport};
pub use readback::{PendingSparseRead, ReadbackError, read_sparse, start_read_sparse};
pub use script::{
    ENTRY_FUNCTION, LookStep, Parameter, ParameterType, Script, ScriptError, ScriptStep,
    StepRunner, interpolation_error,
};
pub use shaders::{ShaderError, SourceLocation};
pub use sparse::{
    BRICK_SIDE, BRICK_VOXELS, Band, BrickCount, BrickTally, FieldFlags, SparseSdf, StepCount,
    StepCounts, TooManyBricks,
};
pub use steepness::{SteepnessCheck, SteepnessProbe};
pub use timer::PassTimer;
pub use voxelize::{
    BrickChoice, ChosenBricks, SDF_FORMAT, SDF_TEXEL_BYTES, SdfFormatError, Voxelization,
    VoxelizeError, Voxelizer, check_sdf_format, sdf_texels,
};
