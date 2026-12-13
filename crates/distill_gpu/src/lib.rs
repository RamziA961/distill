//! GPU passes for distill, written against wgpu so they run inside Bevy's render world or
//! on a bare wgpu device (tests, headless tools).
//!
//! The wgpu version must match Bevy's, so that Bevy's device, queue and textures can be
//! passed straight in.

mod faces;
mod readback;
mod script;
pub mod shaders;
mod steepness;
mod timer;
mod voxelize;

pub use faces::{FaceCheck, FaceMinimums, FaceProbe, FaceReport};
pub use readback::{PendingRead, ReadbackError, read_sdf, start_read_sdf};
pub use script::{
    ENTRY_FUNCTION, Parameter, ParameterType, REACH_PARAMETER, Script, ScriptError, ScriptStep,
};
pub use shaders::{ShaderError, SourceLocation};
pub use steepness::{SteepnessCheck, SteepnessProbe};
pub use timer::PassTimer;
pub use voxelize::{
    BRICK_SIDE, BRICK_VOXELS, BrickCount, SDF_FORMAT, SDF_TEXEL_BYTES, SdfFormatError,
    TooManyBricks, Voxelization, VoxelizeError, Voxelizer, check_sdf_format, sdf_texels,
    sdf_texture_descriptor,
};
