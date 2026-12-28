//! WESL sources, and how they are compiled to validated naga modules.
//!
//! The shared modules form the `distill` WESL package. They import each other as `package::...`,
//! and other shaders import them as `distill::...`. Bevy registers them as embedded shaders
//! under the same paths, so Bevy materials can import them too.
//!
//! The modules below are not Rust modules, but the shaders themselves. Each page says how one
//! works, and has its code at the end. They only exist in these docs.

use std::fmt;

use wesl::{
    CompileOptions, Features,
    resolver::VirtualResolver,
    syntax::{ModulePath, PathOrigin},
};

use crate::format::WHOLE_FLOATS;

/// The WESL package that the shared modules belong to.
pub const PACKAGE: &str = "distill";

/// A WESL module built into this crate.
#[derive(Clone, Copy, Debug)]
pub struct ShaderFile {
    /// The module's name within [`PACKAGE`], e.g. `common_types`.
    pub name: &'static str,
    pub source: &'static str,
}

impl ShaderFile {
    /// The path under which Bevy registers the module as an embedded shader, so that
    /// `distill::<name>` refers to it.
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

/// Adds a page to the docs for each of these shaders, with the comment at the top of its file and
/// its code. The build script makes the pages.
macro_rules! shader_pages {
    ($($name:ident)*) => {
        $(
            #[cfg(doc)]
            #[doc = include_str!(concat!(env!("OUT_DIR"), "/", stringify!($name), ".md"))]
            pub mod $name {}
        )*
    };
}

shader_pages! { remove_crumbs sparse true_distances }

/// The modules that other shaders can import.
pub const LIBRARY: [ShaderFile; 11] = [
    shader_file!("common_types"),
    shader_file!("distance_fns"),
    shader_file!("noise"),
    shader_file!("pattern"),
    shader_file!("lattice"),
    shader_file!("script"),
    shader_file!("sdf"),
    shader_file!("space"),
    shader_file!("sparse"),
    shader_file!("sparse_field"),
    shader_file!("util_fns"),
];

pub(crate) const BLANK: ShaderFile = shader_file!("blank");
pub(crate) const VOXELIZE: ShaderFile = shader_file!("voxelize");
pub(crate) const STEP: ShaderFile = shader_file!("step");
pub(crate) const TRUE_DISTANCES: ShaderFile = shader_file!("true_distances");
pub(crate) const REMOVE_CRUMBS: ShaderFile = shader_file!("remove_crumbs");
pub(crate) const FACES: ShaderFile = shader_file!("faces");
pub(crate) const STEEPNESS: ShaderFile = shader_file!("steepness");
pub(crate) const EXTENT: ShaderFile = shader_file!("extent");

mod location;
mod reference;

pub use location::SourceLocation;
pub use reference::{
    Function, Input, SCRIPT_MODULES, example_script, functions, paragraphs, reference, summary,
};

/// A shader that failed to compile or validate.
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderError {
    /// What went wrong, in one line.
    pub message: String,
    /// Where the error is in the module that was given to [`compile_source`]. `None` if the
    /// error is in another module, or could not be located.
    pub location: Option<SourceLocation>,
    /// The compiler's full report. Its positions refer to the WGSL that `wesl` produced. They
    /// differ from the module's own as soon as it has comments, blank lines or different
    /// formatting.
    pub report: String,
}

impl fmt::Display for ShaderError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.location {
            Some(location) => write!(f, "{location}: {}", self.message),
            None => f.write_str(&self.report),
        }
    }
}

impl std::error::Error for ShaderError {}

impl ShaderError {
    fn from_wesl(error: &wesl::Error, root: &ModulePath, source: &str) -> Self {
        let mut innermost = error;
        let mut location = None;
        while let wesl::Error::Error(diagnostic) = innermost {
            // Checks that run after imports are resolved do not name a module, only the
            // declaration.
            let in_root = match &diagnostic.detail.module_path {
                Some(path) => path == root,
                None => diagnostic
                    .detail
                    .declaration
                    .as_deref()
                    .is_some_and(|name| location::declares(source, name)),
            };
            if let (true, Some(span)) = (in_root, diagnostic.detail.span) {
                location = SourceLocation::of_offset(source, span.start);
            }
            innermost = &diagnostic.error;
        }
        Self {
            message: without_char_range(&innermost.to_string()),
            location,
            report: error.to_string(),
        }
    }

    fn from_naga(
        message: String,
        span: Option<std::ops::Range<usize>>,
        wgsl: &str,
        source: &str,
        report: String,
    ) -> Self {
        Self {
            message,
            location: span
                .and_then(|span| location::map_to_source(wgsl, span.start, span.end, source)),
            report,
        }
    }
}

/// Removes two things from a parse error: the `chars 52..53: ` that `wesl` puts first, because
/// the location already says where the error is, and the list of every token that would have
/// been accepted.
fn without_char_range(message: &str) -> String {
    let message = message
        .strip_prefix("chars ")
        .and_then(|rest| rest.split_once(": "))
        .filter(|(range, _)| range.split_once("..").is_some())
        .map_or(message, |(_, rest)| rest);
    message
        .split_once(", expected `\"")
        .map_or(message, |(unexpected, _)| unexpected)
        .to_string()
}

/// A shader that compiled and validated.
#[derive(Clone, Debug)]
pub struct Compiled {
    pub module: naga::Module,
    /// The WGSL that `module` was read from. Browsers are given this text instead of the module.
    pub(crate) wgsl: String,
}

/// Compiles one of this crate's modules and validates the result.
pub(crate) fn compile(file: ShaderFile) -> Result<Compiled, ShaderError> {
    compile_module(file.module_path(), file.source, None)
}

/// Compiles `source`, a WESL module that can import `distill::...` modules, and validates the
/// result. All of its own declarations are kept, even those that no entry point uses.
pub fn compile_source(source: &str) -> Result<Compiled, ShaderError> {
    let root = ModulePath {
        origin: PathOrigin::Absolute,
        components: vec!["main".to_string()],
    };
    compile_module(root.clone(), source, Some((root, source)))
}

/// Compiles the module at `root`, whose source is `root_source`, and validates the result.
fn compile_module(
    root: ModulePath,
    root_source: &str,
    extra: Option<(ModulePath, &str)>,
) -> Result<Compiled, ShaderError> {
    let mut resolver = VirtualResolver::new();
    for file in LIBRARY.iter().chain([
        &BLANK,
        &VOXELIZE,
        &STEP,
        &TRUE_DISTANCES,
        &REMOVE_CRUMBS,
        &FACES,
        &STEEPNESS,
        &EXTENT,
    ]) {
        resolver.add_module(file.module_path(), file.source.into());
    }
    if let Some((path, source)) = extra {
        resolver.add_module(path, source.into());
    }
    // Bevy compiles WESL with visibility turned off, which makes every declaration public. Do
    // the same here, so that the modules behave the same in both places.
    let options = CompileOptions {
        visibility: false,
        keep_main: true,
        features: Features {
            flags: [("whole_floats".to_string(), WHOLE_FLOATS.into())].into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let wgsl = wesl::compile(&root, &options, &resolver)
        .map_err(|e| ShaderError::from_wesl(&e, &root, root_source))?
        .to_string();

    let module = naga::front::wgsl::parse_str(&wgsl).map_err(|e| {
        let span = e.labels().next().and_then(|(span, _)| span.to_range());
        let message = e.message().to_string();
        ShaderError::from_naga(message, span, &wgsl, root_source, e.emit_to_string(&wgsl))
    })?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    )
    .validate(&module)
    .map_err(|e| {
        // If naga labels a span with words, such as "invalid function call", the error is there.
        // The other spans only name parts of the module, and the span of an argument points at
        // its declaration. Of those, take the narrowest, which is the most specific: an
        // expression, for example, and not the function around it.
        let span = e
            .spans()
            .filter_map(|(span, label)| Some((span.to_range()?, label)))
            .min_by_key(|(range, label)| (label.starts_with("naga::ir::"), range.len()))
            .map(|(range, _)| range);
        let mut message = e.as_inner().to_string();
        let mut cause = std::error::Error::source(e.as_inner());
        while let Some(error) = cause {
            message.push_str(&format!(": {error}"));
            cause = error.source();
        }
        ShaderError::from_naga(message, span, &wgsl, root_source, e.emit_to_string(&wgsl))
    })?;
    Ok(Compiled { module, wgsl })
}

#[cfg(test)]
pub(crate) mod tests {
    use naga::{Module, TypeInner, proc::Layouter};

    use super::*;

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

    /// Compiles each module as the root, so that every declaration in it is checked. If a module
    /// were only imported, its unused declarations would be left out.
    #[test]
    fn library_modules_compile() {
        for file in LIBRARY {
            compile(file).unwrap_or_else(|e| panic!("{}: {e}", file.name));
        }
    }
}
