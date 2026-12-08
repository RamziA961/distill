//! WESL sources and their compilation to validated naga modules.
//!
//! The shared modules form the `distill` WESL package: they import each other as
//! `package::...`, and other shaders import them as `distill::...`. Bevy registers them as
//! embedded shaders under the same paths, so Bevy materials can import them too.

use wesl::{
    CompileOptions,
    resolver::VirtualResolver,
    syntax::{ModulePath, PathOrigin},
};

/// The WESL package the shared modules belong to.
pub const PACKAGE: &str = "distill";

/// A WESL module built into this crate.
#[derive(Clone, Copy, Debug)]
pub struct ShaderFile {
    /// The module's name within [`PACKAGE`], e.g. `common_types`.
    pub name: &'static str,
    pub source: &'static str,
}

impl ShaderFile {
    /// Where Bevy finds the module when it is registered as an embedded shader, so that
    /// `distill::<name>` resolves to it.
    pub fn embedded_path(&self) -> String {
        format!("embedded://{PACKAGE}/{}.wesl", self.name)
    }

    fn module_path(&self) -> ModulePath {
        ModulePath {
            origin: PathOrigin::Package(PACKAGE.to_string()),
            components: vec![self.name.to_string()],
        }
    }
}

macro_rules! shader_file {
    ($name:literal) => {
        ShaderFile {
            name: $name,
            source: include_str!(concat!("shaders/", $name, ".wesl")),
        }
    };
}

/// Modules other shaders import.
pub const LIBRARY: [ShaderFile; 6] = [
    shader_file!("common_types"),
    shader_file!("distance_fns"),
    shader_file!("noise"),
    shader_file!("script"),
    shader_file!("sdf"),
    shader_file!("util_fns"),
];

pub(crate) const VOXELIZE: ShaderFile = shader_file!("voxelize");

/// A shader that failed to compile or validate, with the compiler's report.
#[derive(Clone, Debug, thiserror::Error)]
#[error("{0}")]
pub struct ShaderError(pub String);

/// Compiles one of this crate's modules and validates the result.
pub(crate) fn compile(file: ShaderFile) -> Result<naga::Module, ShaderError> {
    compile_module(file.module_path(), None)
}

/// Compiles `source`, a WESL module that may import `distill::...` modules, and validates
/// the result. All of its own declarations are kept, even those no entry point uses.
pub fn compile_source(source: &str) -> Result<naga::Module, ShaderError> {
    let root = ModulePath {
        origin: PathOrigin::Absolute,
        components: vec!["main".to_string()],
    };
    compile_module(root.clone(), Some((root, source)))
}

fn compile_module(
    root: ModulePath,
    extra: Option<(ModulePath, &str)>,
) -> Result<naga::Module, ShaderError> {
    let mut resolver = VirtualResolver::new();
    for file in LIBRARY.iter().chain([&VOXELIZE]) {
        resolver.add_module(file.module_path(), file.source.into());
    }
    if let Some((path, source)) = extra {
        resolver.add_module(path, source.into());
    }
    // Bevy compiles WESL with visibility off, so every declaration is public; match it so
    // the modules behave the same in both places.
    let options = CompileOptions {
        visibility: false,
        keep_main: true,
        ..Default::default()
    };
    let wgsl = wesl::compile(&root, &options, &resolver)
        .map_err(|e| ShaderError(e.to_string()))?
        .to_string();

    let module =
        naga::front::wgsl::parse_str(&wgsl).map_err(|e| ShaderError(e.emit_to_string(&wgsl)))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    )
    .validate(&module)
    .map_err(|e| ShaderError(e.emit_to_string(&wgsl)))?;
    Ok(module)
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

    /// Each module compiled as the root, so every declaration in it is checked; an import
    /// alone would leave unused ones out.
    #[test]
    fn library_modules_compile() {
        for file in LIBRARY {
            compile(file).unwrap_or_else(|e| panic!("{}: {e}", file.name));
        }
    }
}
