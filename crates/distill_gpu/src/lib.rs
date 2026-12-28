//! GPU passes for distill. They are written against wgpu, so they run both inside Bevy's render
//! world and on a plain wgpu device, as in tests and tools without a window.
//!
//! The wgpu version must match Bevy's, so that Bevy's device, queue and textures can be passed
//! straight in.

mod attributes;
mod band;
mod blank;
mod building;
mod counts;
mod extent;
mod faces;
mod field_pass;
mod format;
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
pub use building::Building;
pub use counts::{BrickCount, BrickTally, FieldFlags, Reads, StepCount, StepCounts};
pub use extent::{CornerExtent, ExtentCheck, ExtentProbe};
pub use faces::{FaceCheck, FaceMinimums, FaceProbe, FaceReport};
pub use format::{
    SDF_FEATURE, SDF_FORMAT, SDF_TEXEL_BYTES, SdfFormatError, check_sdf_format, sdf_texels,
};
pub use parameters::{Limits, Parameter, ParameterType, ScriptValues};
pub use readback::{PendingSparseRead, ReadbackError, read_sparse, start_read_sparse};
pub use remove_crumbs::RemoveCrumbs;
pub use script::{ENTRY_FUNCTION, Script, ScriptError};
pub use shaders::{ShaderError, SourceLocation};
pub use sparse::{BRICK_SIDE, BRICK_VOXELS, Banded, SparseSdf, TooManyBricks};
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
