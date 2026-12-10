//! GPU passes for distill, written against wgpu so they run inside Bevy's render world or
//! on a bare wgpu device (tests, headless tools).
//!
//! The wgpu version must match Bevy's, so that Bevy's device, queue and textures can be
//! passed straight in.

mod readback;
mod script;
pub mod shaders;
mod voxelize;

pub use readback::{PendingRead, ReadbackError, read_sdf, start_read_sdf};
pub use script::{ENTRY_FUNCTION, Parameter, ParameterType, Script, ScriptError, ScriptStep};
pub use shaders::{ShaderError, SourceLocation};
pub use voxelize::{SDF_FORMAT, Voxelizer, sdf_texture_descriptor};
