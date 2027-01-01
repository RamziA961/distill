//! The shaders of this crate's own passes. Each page says how one works, and has its code at the end.
//!
//! They import from the library in [`distill_script::shaders`], which also compiles them, and from
//! each other.
//!
//! These are not Rust modules, and only exist in the docs.

use distill_script::shaders::{self, Compiled, ShaderError, ShaderFile};

macro_rules! shader_file {
    ($name:literal) => {
        ShaderFile {
            name: $name,
            source: include_str!(concat!("shaders/", $name, ".wesl")),
        }
    };
}

// A page for each shader, which the build script makes.
include!(concat!(env!("OUT_DIR"), "/shader_pages.rs"));

pub(crate) const ANSWERS: ShaderFile = shader_file!("answers");
pub(crate) const BLANK: ShaderFile = shader_file!("blank");
pub(crate) const EXTENT: ShaderFile = shader_file!("extent");
pub(crate) const FACES: ShaderFile = shader_file!("faces");
pub(crate) const REMOVE_CRUMBS: ShaderFile = shader_file!("remove_crumbs");
pub(crate) const STEEPNESS: ShaderFile = shader_file!("steepness");
pub(crate) const STEP: ShaderFile = shader_file!("step");
pub(crate) const TRUE_DISTANCES: ShaderFile = shader_file!("true_distances");
pub(crate) const VOXELIZE: ShaderFile = shader_file!("voxelize");

/// Compiles one of the shaders above, and checks it.
pub(crate) fn compile(file: ShaderFile) -> Result<Compiled, ShaderError> {
    // These are the ones that others import from.
    shaders::compile(file, &[FACES, TRUE_DISTANCES])
}

#[cfg(test)]
pub(crate) mod tests {
    use naga::{Module, TypeInner, proc::Layouter};

    /// The size in bytes of the global variable `name`, or of one of its elements if it is an
    /// array.
    pub(crate) fn binding_size(module: &Module, name: &str) -> u32 {
        let mut layouter = Layouter::default();
        layouter.update(module.to_ctx()).unwrap();
        let (_, global) = module
            .global_variables
            .iter()
            .find(|(_, g)| g.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no global named {name}"));
        match module.types[global.ty].inner {
            TypeInner::Array { stride, .. } => stride,
            _ => layouter[global.ty].size,
        }
    }
}
