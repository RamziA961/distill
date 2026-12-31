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

use std::{
    borrow::Cow,
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use wesl::{
    CompileOptions, Features,
    error::{ResolveError, UsageError},
    pass::Module,
    resolver::{Resolver, VirtualResolver},
    syntax::{ModulePath, PathOrigin},
};
use wgsl_parse::SyntaxNode;

use crate::{format::WHOLE_FLOATS, written};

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

        /// The shaders that have a page.
        #[cfg(test)]
        const PAGES: &[&str] = &[$(stringify!($name)),*];
    };
}

shader_pages! {
    answers asked_input blank common_types distance_fns extent faces lattice noise pattern remove_crumbs script
    script_entry script_input script_points sdf space sparse sparse_field steepness step true_distances util_fns voxelize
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
pub(crate) const ANSWERS: ShaderFile = shader_file!("answers");
/// Takes the place of `script_input` in the library, for scripts that run at a list of points.
pub(crate) const ASKED_INPUT: ShaderFile = ShaderFile {
    name: "script_input",
    ..shader_file!("asked_input")
};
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
        let mut message = without_char_range(&innermost.to_string());
        // The compiler does not say where a wrong import is.
        let place = |words: &[&str]| {
            let at = written::place_of(source, words)?;
            SourceLocation::of_offset(source, at)
        };
        match innermost {
            wesl::Error::ResolveError(ResolveError::ModuleNotFound(path, _)) => {
                if let Some(name) = crate::modules::name_at(path) {
                    message = format!("the object has no module `{name}`");
                    location = place(&[name]);
                }
            }
            wesl::Error::UsageError(UsageError::NotFound(path, name)) => {
                message = format!("`{path}` has nothing called `{name}`");
                let module = path.components.last();
                location = module.and_then(|module| place(&[module, name]));
            }
            _ => {}
        }
        Self {
            message,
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
    compile_module(file.module_path(), file.source, &[], &[]).compiled
}

/// Compiles a shader that can import from the library, and checks it. Everything that it declares
/// is kept, even what no entry point uses.
pub fn compile_source(source: &str) -> Result<Compiled, ShaderError> {
    compile_with(source, &[], &[]).compiled
}

/// What came of compiling a shader that can import the modules of an object.
pub(crate) struct Attempt {
    pub compiled: Result<Compiled, ShaderError>,
    /// The names of the modules that it uses, itself or through others. If it does not compile,
    /// these are the ones that the compiler came to.
    pub modules: BTreeSet<String>,
}

/// Does the same as [`compile_source`], with `instead` in the place of the library's modules that
/// have the same names.
///
/// `object` are the names and texts of the object's own modules, which the source can import too.
pub(crate) fn compile_with(
    source: &str,
    instead: &[ShaderFile],
    object: &[(String, String)],
) -> Attempt {
    let root = ModulePath {
        origin: PathOrigin::Absolute,
        components: vec!["main".to_string()],
    };
    compile_module(root, source, instead, object)
}

/// Compiles the module `name` of `object`, the names and texts of an object's modules, by itself.
pub(crate) fn compile_object_module(name: &str, object: &[(String, String)]) -> Attempt {
    let (_, source) = (object.iter().find(|(other, _)| other == name)).expect("it is one of them");
    compile_module(crate::modules::path(name), source, &[], object)
}

/// Finds the library under one name, whoever imports it. WESL lets every package have libraries of
/// its own, so it calls the library `object/distill` where a module of an object imports it.
struct OnePlace {
    sources: VirtualResolver<'static>,
    /// The names of the object's modules that were asked for. The compiler only asks for what the
    /// shader uses.
    asked: RefCell<BTreeSet<String>>,
}

/// The name of `package` by itself: `distill` for `object/distill`.
pub(crate) fn own_name(package: &str) -> &str {
    package.rsplit_once('/').map_or(package, |(_, last)| last)
}

impl Resolver for OnePlace {
    fn resolve_source<'a>(&'a self, path: &ModulePath) -> Result<Cow<'a, str>, ResolveError> {
        if let Some(name) = crate::modules::name_at(path) {
            self.asked.borrow_mut().insert(name.to_string());
        }
        self.sources.resolve_source(&self.canonical_path(path))
    }

    fn canonical_path(&self, path: &ModulePath) -> ModulePath {
        in_one_place(path)
    }
}

/// The path of the module at `path`, whichever package imports it.
fn in_one_place(path: &ModulePath) -> ModulePath {
    let mut path = path.clone();
    if let PathOrigin::Package(name) = &mut path.origin {
        *name = own_name(name).to_string();
    }
    path
}

/// Finds the shaders in `sources` that import a name in a circle: each of them only has it from the
/// next, and none declares it. The compiler would follow such a circle forever, so it must not be
/// given one. Returns the path of each with the mistake.
pub(crate) fn circular_imports(sources: &[(ModulePath, &str)]) -> Vec<(ModulePath, ShaderError)> {
    // The compiler says what is wrong with those that cannot be read.
    let modules: BTreeMap<_, _> = (sources.iter())
        .filter_map(|(path, source)| {
            let module = Module::new(path.clone(), source.parse().ok()?);
            Some((path.to_string(), (module, *source)))
        })
        .collect();
    // Where the shader at `path` has `name` from, if it does not declare it.
    let next = |(path, name): &(String, String)| {
        let (module, _) = modules.get(path)?;
        let mut declared = module.syntax.global_declarations.iter();
        if declared.any(|declared| declared.ident().is_some_and(|it| *it.name() == *name)) {
            return None;
        }
        let mut imports = module.imports.iter();
        let (_, item) = imports.find(|(import, _)| *import.name() == *name)?;
        let from = in_one_place(&item.path).to_string();
        Some((from, item.ident.name().to_string()))
    };
    let circle = |path: &str, name: &str| {
        let start = (path.to_string(), name.to_string());
        let mut passed = BTreeSet::new();
        let mut at = next(&start)?;
        while at != start {
            if !passed.insert(at.clone()) {
                // The circle is further on, and this only leads to it.
                return None;
            }
            at = next(&at)?;
        }
        Some(())
    };
    let wrong = modules.iter().filter_map(|(path, (module, source))| {
        let mut names: Vec<_> = (module.imports.iter())
            .map(|(name, item)| (name.name().to_string(), item.ident.name().to_string()))
            .collect();
        names.sort();
        let (_, name) = names
            .iter()
            .find(|(name, _)| circle(path, name).is_some())?;
        let message = format!("`{name}` is imported in a circle, and declared nowhere");
        let at = written::place_of(source, &[name]);
        let error = ShaderError {
            location: at.and_then(|at| SourceLocation::of_offset(source, at)),
            report: message.clone(),
            message,
        };
        Some((module.path.clone(), error))
    });
    wrong.collect()
}

/// Compiles the module at `root`, whose source is `root_source`, and validates the result.
/// `instead` takes the place of this crate's own modules with the same names.
fn compile_module(
    root: ModulePath,
    root_source: &str,
    instead: &[ShaderFile],
    object: &[(String, String)],
) -> Attempt {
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
        &ANSWERS,
    ]) {
        resolver.add_module(file.module_path(), file.source.into());
    }
    for file in instead {
        resolver.add_module(file.module_path(), file.source.into());
    }
    for (name, source) in object {
        resolver.add_module(crate::modules::path(name), source.clone().into());
    }
    resolver.add_module(root.clone(), root_source.to_string().into());
    let shaders = OnePlace {
        sources: resolver,
        asked: RefCell::default(),
    };
    let compiled = compile_root(&root, root_source, &shaders).map_err(|error| {
        let is_module = |path: &ModulePath| shaders.sources.resolve_source(path).is_ok();
        ShaderError {
            message: crate::modules::with_wesl_names(&error.message, is_module),
            ..error
        }
    });
    Attempt {
        compiled,
        modules: shaders.asked.into_inner(),
    }
}

/// Compiles the module at `root`, whose source is `root_source`, with those in `shaders`.
fn compile_root(
    root: &ModulePath,
    root_source: &str,
    shaders: &OnePlace,
) -> Result<Compiled, ShaderError> {
    // Those of an object's modules were found before, so only the root can still have one.
    let circular = circular_imports(&[(root.clone(), root_source)]);
    if let Some((_, error)) = circular.into_iter().next() {
        return Err(error);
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
    let wgsl = wesl::compile(root, &options, shaders)
        .map_err(|e| ShaderError::from_wesl(&e, root, root_source))?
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
        for file in LIBRARY.into_iter().chain([ASKED_INPUT]) {
            compile(file).unwrap_or_else(|e| panic!("{}: {e}", file.name));
        }
    }
}
