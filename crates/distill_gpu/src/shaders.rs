//! The shaders, and how they are compiled.
//!
//! They are written in WESL, which is WGSL with imports. [`compile_source`] turns a shader and all
//! that it imports into one that the GPU can run. It checks it as well, so that a mistake is found
//! before the GPU sees it.
//!
//! Some shaders are a library, which others can import: see [`LIBRARY`]. Scripts can only import
//! those in [`SCRIPT_MODULES`], as `distill::sdf` for example. Bevy knows the library under the
//! same names, so the app's own materials use it too.
//!
//! [`functions`] and [`reference()`] describe the library to people who write scripts, for the
//! app's panel and for agents. They read the comments in the shaders.
//!
//! The modules below are not Rust modules, but the shaders themselves. Each page says how one
//! works, and has its code at the end. They only exist in these docs.

use std::{borrow::Cow, fmt};

use wesl::{
    CompileOptions, Features,
    mangler::{EscapeMangler, Mangler},
    resolver::VirtualResolver,
    syntax::{ModulePath, PathOrigin},
};

use crate::format::WHOLE_FLOATS;

/// The name under which the library is imported, as in `import distill::sdf::box;`.
pub const PACKAGE: &str = "distill";

/// A shader that is built into this crate.
#[derive(Clone, Copy, Debug)]
pub struct ShaderFile {
    /// Its name, such as `sdf` for `distill::sdf`.
    pub name: &'static str,
    /// Its code.
    pub source: &'static str,
}

impl ShaderFile {
    /// The path that Bevy has to load it from, so that Bevy's own shaders can import it as
    /// `distill::<name>`.
    pub fn embedded_path(&self) -> String {
        format!("embedded://{PACKAGE}/{}.wesl", self.name)
    }

    fn module_path(&self) -> ModulePath {
        module_in(PACKAGE, self.name)
    }
}

/// The path of the module `name` in `package`.
pub(crate) fn module_in(package: &str, name: &str) -> ModulePath {
    ModulePath {
        origin: PathOrigin::Package(package.to_string()),
        components: vec![name.to_string()],
    }
}

/// The name of `package` as one that `outer` imports. Each package that imports `distill` can have
/// a version of its own this way. The compiler looks for it under this name.
pub(crate) fn package_in(outer: &str, package: &str) -> String {
    format!("{outer}/{package}")
}

/// What the function `name` of the library's module `module` is called in a [`Compiled`] shader.
pub(crate) fn compiled_name(module: &str, name: &str) -> String {
    MANGLER.mangle(&module_in(PACKAGE, module), name)
}

/// How the compiler names what a shader imports, so that names from two modules never clash.
const MANGLER: EscapeMangler = EscapeMangler;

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

        /// The shaders that have a page.
        #[cfg(test)]
        const PAGES: &[&str] = &[$(stringify!($name)),*];
    };
}

shader_pages! {
    blank common_types contour distance_fns extent faces lattice noise pattern remove_crumbs script
    script_entry script_input sdf space sparse sparse_field steepness step true_distances util_fns voxelize
}

/// The shaders that others can import. `distill_bevy` gives them to Bevy, so that the preview can
/// use them.
pub const LIBRARY: [ShaderFile; 12] = [
    shader_file!("common_types"),
    shader_file!("distance_fns"),
    shader_file!("noise"),
    shader_file!("pattern"),
    shader_file!("lattice"),
    shader_file!("script"),
    shader_file!("script_input"),
    shader_file!("sdf"),
    shader_file!("space"),
    shader_file!("sparse"),
    shader_file!("sparse_field"),
    shader_file!("util_fns"),
];

pub(crate) const BLANK: ShaderFile = shader_file!("blank");
/// This imports the scripts that `exact` joins, so it only compiles together with them.
pub(crate) const CONTOUR: ShaderFile = shader_file!("contour");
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

/// Why a shader could not be compiled.
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderError {
    /// What went wrong, in one line.
    pub message: String,
    /// Where the mistake is in the shader that was given to [`compile_source`]. This is `None` if
    /// it is in another one, or if it could not be found.
    pub location: Option<SourceLocation>,
    /// Everything that the compiler said. Its line numbers are those of the WGSL that the shader
    /// was turned into, and differ from the shader's own.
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

/// A shader that was compiled and found to be correct.
#[derive(Clone, Debug)]
pub struct Compiled {
    /// The compiled shader, in the form that wgpu takes.
    pub module: naga::Module,
    /// The WGSL that `module` was read from. Browsers are given this text instead of the module.
    pub(crate) wgsl: String,
}

/// Compiles one of this crate's modules and validates the result.
pub(crate) fn compile(file: ShaderFile) -> Result<Compiled, ShaderError> {
    compile_module(file.module_path(), file.source, &[])
}

/// Compiles a shader that can import from the library, and checks it. Everything that it declares
/// is kept, even what no entry point uses.
pub fn compile_source(source: &str) -> Result<Compiled, ShaderError> {
    compile_with(source, &[])
}

/// Does the same as [`compile_source`] for a shader that also imports `modules`, each given as its
/// path and its code.
pub(crate) fn compile_with(
    source: &str,
    modules: &[(ModulePath, Cow<str>)],
) -> Result<Compiled, ShaderError> {
    let root = ModulePath {
        origin: PathOrigin::Absolute,
        components: vec!["main".to_string()],
    };
    compile_module(root, source, modules)
}

/// Compiles the module at `root`, whose source is `root_source`, and validates the result. It can
/// import `modules` besides this crate's own.
fn compile_module(
    root: ModulePath,
    root_source: &str,
    modules: &[(ModulePath, Cow<str>)],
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
    for (path, code) in modules {
        resolver.add_module(path.clone(), (&**code).into());
    }
    resolver.add_module(root.clone(), root_source.into());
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

    #[test]
    fn every_shader_has_a_page() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src/shaders");
        let mut shaders: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .filter_map(|file| {
                let name = file.unwrap().file_name().into_string().unwrap();
                name.strip_suffix(".wesl").map(str::to_string)
            })
            .collect();
        shaders.sort();
        let mut pages = PAGES.to_vec();
        pages.sort();
        assert_eq!(pages, shaders, "list each shader in `shader_pages!`");
        for shader in shaders {
            let source = std::fs::read_to_string(format!("{folder}/{shader}.wesl")).unwrap();
            assert!(
                summary(&source).is_some(),
                "say what {shader}.wesl is for at its top"
            );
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
