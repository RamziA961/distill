//! WGSL sources and the composer that resolves their `#import`s.
//!
//! The shared modules declare `#define_import_path distill::...`, which both naga_oil and
//! Bevy's shader loader understand, so Bevy materials can import them too.

use std::fmt;

use naga_oil::compose::{ComposableModuleDescriptor, Composer, NagaModuleDescriptor};

/// A WGSL file built into this crate.
#[derive(Clone, Copy, Debug)]
pub struct ShaderFile {
    /// Where the file lives in this crate, used in error messages and as Bevy's asset path.
    pub path: &'static str,
    pub source: &'static str,
}

macro_rules! shader_file {
    ($name:literal) => {
        ShaderFile {
            path: concat!("distill_gpu/shaders/", $name),
            source: include_str!(concat!("shaders/", $name)),
        }
    };
}

/// Modules other shaders import, each after the modules it imports.
pub const LIBRARY: [ShaderFile; 3] = [
    shader_file!("common_types.wgsl"),
    shader_file!("distance_fns.wgsl"),
    shader_file!("util_fns.wgsl"),
];

pub(crate) const VOXELIZE: ShaderFile = shader_file!("voxelize.wgsl");

/// A shader that failed to compose or validate, with naga's report.
#[derive(Clone, Debug)]
pub struct ShaderError(pub String);

impl fmt::Display for ShaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ShaderError {}

/// A composer that can resolve imports of [`LIBRARY`] modules.
pub fn composer() -> Result<Composer, ShaderError> {
    let mut composer = Composer::default();
    for file in LIBRARY {
        let added = composer.add_composable_module(ComposableModuleDescriptor {
            source: file.source,
            file_path: file.path,
            ..Default::default()
        });
        if let Err(e) = added {
            return Err(ShaderError(e.emit_to_string(&composer)));
        }
    }
    Ok(composer)
}

/// Composes `file` with the [`LIBRARY`] and validates the result.
pub fn compose(file: ShaderFile) -> Result<naga::Module, ShaderError> {
    let mut composer = composer()?;
    let module = composer.make_naga_module(NagaModuleDescriptor {
        source: file.source,
        file_path: file.path,
        ..Default::default()
    });
    module.map_err(|e| ShaderError(e.emit_to_string(&composer)))
}

#[cfg(test)]
pub(crate) mod tests {
    use naga::{Module, TypeInner, proc::Layouter};

    use super::*;

    /// Size in bytes of the global variable `name`, or of one element if it is an array.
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

    #[test]
    fn library_modules_compose() {
        composer().unwrap_or_else(|e| panic!("{e}"));
    }
}
