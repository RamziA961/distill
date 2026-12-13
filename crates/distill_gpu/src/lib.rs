//! GPU passes for distill, written against wgpu so they run inside Bevy's render world or
//! on a bare wgpu device (tests, headless tools).
//!
//! The wgpu version must match Bevy's, so that Bevy's device, queue and textures can be
//! passed straight in.

mod faces;
mod readback;
mod script;
pub mod shaders;
mod sparse;
mod steepness;
mod timer;
mod voxelize;

pub use faces::{FaceCheck, FaceMinimums, FaceProbe, FaceReport};
pub use readback::{
    PendingRead, PendingSparseRead, ReadbackError, read_sdf, read_sparse, start_read_sdf,
    start_read_sparse,
};
pub use script::{
    ENTRY_FUNCTION, Parameter, ParameterType, REACH_PARAMETER, Script, ScriptError, ScriptStep,
    StepRunner,
};
pub use shaders::{ShaderError, SourceLocation};
pub use sparse::{
    BRICK_SIDE, BRICK_VOXELS, BrickCount, BrickTally, Densifier, SparseSdf, TooManyBricks,
};
pub use steepness::{SteepnessCheck, SteepnessProbe};
pub use timer::PassTimer;
pub use voxelize::{
    SDF_FORMAT, SDF_TEXEL_BYTES, SdfFormatError, Voxelization, VoxelizeError, Voxelizer,
    check_sdf_format, sdf_texels, sdf_texture_descriptor,
};
