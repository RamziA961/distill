//! User scripts, compiled and checked on the CPU: a WESL function run at the points of a
//! sparse field, reading one field and writing another. `step` runs them.
//!
//! A script defines
//!
//! ```wgsl
//! fn sdf(p: vec3<f32>, d: f32) -> f32
//! ```
//!
//! returning the new field at `p` (a voxel centre, in model units) given the input field
//! `d` there. It may import `distill::script` for `sample_sdf` and the grid, and
//! `distill::sdf`, `distill::noise` and `distill::pattern` for shapes, noise and patterns. Its parameters
//! are WGSL `override` declarations, set by name for each step: see `parameters`.

use std::sync::Arc;

use naga::{Expression, Module, ScalarKind, TypeInner};

use crate::{
    attributes,
    parameters::{self, Parameter, ParameterType, ScriptValues},
    shaders::{self, Compiled, ShaderError},
    written::{self, Form},
};

/// The function every script defines.
pub const ENTRY_FUNCTION: &str = "sdf";

/// Appended to every script, after what loads its values, to run its `sdf`. Appended rather than prepended so errors in the
/// script keep its own line numbers.
const HOST_ENTRY: &str = include_str!("shaders/script_entry.wesl");

/// Why a script cannot run.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ScriptError {
    #[error(transparent)]
    Shader(#[from] ShaderError),
    #[error(
        "a script must define `fn {ENTRY_FUNCTION}(p: vec3<f32>, d: f32) -> f32`{}",
        .0.as_deref().map(|found| format!("; found `{found}`")).unwrap_or_default()
    )]
    MissingEntry(Option<String>),
    #[error("the script has no parameter named `{0}`")]
    UnknownParameter(String),
    #[error("parameter `{0}` has no default, so it needs a value")]
    MissingParameter(String),
    #[error("parameter `{name}` is {ty}, which {value} is not")]
    InvalidValue {
        name: String,
        ty: ParameterType,
        value: f64,
    },
    #[error("parameter `{name}` takes {choices}, which {value} is not")]
    NotAChoice {
        name: String,
        /// Those there are, as "0 (add) or 1 (cut)".
        choices: String,
        value: f64,
    },
    #[error(
        "parameter `{name}` is set {limits}, which {value} is not; to go past that, write it in \
         the script"
    )]
    PastLimits {
        name: String,
        /// "from 0 to 1".
        limits: String,
        value: f64,
    },
    #[error(
        "parameter `{name}` is {ty}; `@min`, `@max` and `@nudge` are for numbers, and are to be \
         ones it can hold"
    )]
    LimitsOf { name: String, ty: ParameterType },
    #[error("parameter `{name}` is {ty}; `@choices` are for u32 and i32")]
    ChoicesOf { name: String, ty: ParameterType },
    /// One of distill's own attributes is not written as it should be.
    #[error("{}{message}", .location.map(|at| format!("{at}: ")).unwrap_or_default())]
    Attribute {
        message: String,
        location: Option<crate::SourceLocation>,
    },
    #[error("parameter `{0}` has an `@id`; scripts set parameters by name, so leave the `@id` out")]
    ParameterId(String),
    #[error("parameter `{name}` is {ty}; parameters must be f32, i32, u32 or bool")]
    UnsupportedParameter { name: String, ty: String },
    /// The GPU refused the step. Checks before it should have caught any mistake in the
    /// script or its values, so this is a bug in distill or the driver.
    #[error("the GPU refused the script: {0}")]
    Pipeline(String),
}

impl ScriptError {
    /// Where in the script the error is, for compile errors in the script's own code.
    pub fn location(&self) -> Option<crate::SourceLocation> {
        match self {
            Self::Shader(error) => error.location,
            Self::Attribute { location, .. } => *location,
            _ => None,
        }
    }
}

/// A script that compiled and validated, ready to build steps from.
#[derive(Clone, Debug)]
pub struct Script {
    /// With the entry points that run it.
    pub(crate) shader: Arc<Compiled>,
    form: Form,
    /// See [`Self::wording`].
    wording: u64,
    parameters: Vec<Parameter>,
    /// Which of the parameters are read from a uniform as it runs, in the order it holds
    /// them. The rest are built into its pipelines.
    loaded: Vec<Parameter>,
    /// Whether its `sdf` reads its input: `d`, or the input field through `sample_sdf`.
    reads_input: bool,
}

impl Script {
    /// Compiles and validates `source`. Nothing runs on the GPU, so this is cheap enough to
    /// do on every edit.
    ///
    /// Errors in the script's own code carry their line and column in `source`
    /// ([`ScriptError::location`]). Known limit: naga places some type errors only at an
    /// expression's origin, so a `return` of the wrong type points at the parameter it
    /// returns rather than at the `return`.
    pub fn compile(source: &str) -> Result<Self, ScriptError> {
        // Compile the script alone first, so a missing or misshapen `sdf` is reported as
        // such rather than as an error in the host's entry point.
        let written = source;
        let (source, said) = attributes::take(source)?;
        let alone = shaders::compile_source(&source)?.module;
        check_entry(&alone)?;
        let reads_input = reads_input(&alone);

        // The library modules declare none, so every override is the script's own.
        let mut parameters = parameters::declared(&alone)?;
        attributes::describe(&mut parameters, said)?;
        for (name, formula) in written::formulas(written) {
            if let Some(parameter) = parameters.iter_mut().find(|p| p.name == name) {
                parameter.formula = Some(formula);
            }
        }
        let constants = parameters::needed_to_build(&alone);
        let loaded: Vec<_> = parameters
            .iter()
            .filter(|parameter| !constants.contains(parameter.name.as_str()))
            .cloned()
            .collect();
        let source = parameters::loading(&source, &loaded);
        let shader = shaders::compile_source(&format!("{source}\n{HOST_ENTRY}"))?;
        Ok(Self {
            shader: Arc::new(shader),
            form: Form::of(written, &loaded).0,
            wording: written::wording(written),
            parameters,
            loaded,
            reads_input,
        })
    }

    /// `source` compiled, if it differs from this script only in numbers it loads as it runs:
    /// the same programs then run it, and compiling it is left out. `None` if it differs
    /// otherwise, or gives a parameter a number it does not take.
    pub fn with_numbers_of(&self, source: &str) -> Option<Self> {
        let (form, numbers) = Form::of(source, &self.loaded);
        if form != self.form {
            return None;
        }
        let mut script = self.clone();
        for parameter in script.parameters.iter_mut().chain(&mut script.loaded) {
            if let Some(&(_, number)) = numbers.iter().find(|(name, _)| *name == parameter.name) {
                parameter.check(number).ok()?;
                parameter.default = Some(parameter.ty.told(number));
            }
        }
        Some(script)
    }

    /// A number scripts share if they differ only in the numbers their parameters have, those
    /// built into the programs that run them included.
    pub fn wording(&self) -> u64 {
        self.wording
    }

    /// Whether the programs that run it run `other` too, but for values built into them.
    pub fn shares_programs(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.shader, &other.shader)
    }

    /// Whether its `sdf` reads its input, `d` or the field through `sample_sdf`: a script
    /// that makes a shape of its own asks nothing of the field before it.
    pub fn reads_input(&self) -> bool {
        self.reads_input
    }

    #[cfg(test)]
    pub(crate) fn loaded(&self) -> &[Parameter] {
        &self.loaded
    }

    pub fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }

    /// `given` as the script takes them, with the defaults of those left out. They must name
    /// only this script's parameters, suit their types and cover those without a default.
    pub fn values(&self, given: &[(&str, f64)]) -> Result<ScriptValues, ScriptError> {
        parameters::check(&self.parameters, given)?;
        Ok(ScriptValues::new(&self.loaded, given))
    }
}

/// Whether the `sdf` of `module`, a script alone, reads its input: uses its `d`, or reads
/// a storage buffer or texture, which only the input field's bindings are. Yes if that
/// cannot be told.
fn reads_input(module: &Module) -> bool {
    let Some((handle, function)) = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some(ENTRY_FUNCTION))
    else {
        return true;
    };
    let Ok(info) = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    )
    .validate(module) else {
        return true;
    };
    // Its uses include those of the functions it calls.
    let info = &info[handle];
    let reads_d = function.expressions.iter().any(|(expression, kind)| {
        matches!(kind, Expression::FunctionArgument(1)) && info[expression].ref_count > 0
    });
    let reads_field = module.global_variables.iter().any(|(global, variable)| {
        let field = matches!(
            variable.space,
            naga::AddressSpace::Storage { .. } | naga::AddressSpace::Handle
        );
        field && !info[global].is_empty()
    });
    reads_d || reads_field
}

/// Checks that the script's `sdf` takes a point and a distance and returns a distance.
fn check_entry(module: &Module) -> Result<(), ScriptError> {
    let Some((_, function)) = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some(ENTRY_FUNCTION))
    else {
        return Err(ScriptError::MissingEntry(None));
    };

    let is = |ty, size: Option<naga::VectorSize>| match module.types[ty].inner {
        TypeInner::Scalar(s) => size.is_none() && s.kind == ScalarKind::Float && s.width == 4,
        TypeInner::Vector { size: v, scalar } => {
            Some(v) == size && scalar.kind == ScalarKind::Float && scalar.width == 4
        }
        _ => false,
    };
    let fits = function.arguments.len() == 2
        && is(function.arguments[0].ty, Some(naga::VectorSize::Tri))
        && is(function.arguments[1].ty, None)
        && function.result.as_ref().is_some_and(|r| is(r.ty, None));
    if fits {
        return Ok(());
    }

    let type_name = |ty| wgsl_type_name(module, ty);
    let arguments: Vec<_> = function.arguments.iter().map(|a| type_name(a.ty)).collect();
    let result = function
        .result
        .as_ref()
        .map(|r| format!(" -> {}", type_name(r.ty)))
        .unwrap_or_default();
    Err(ScriptError::MissingEntry(Some(format!(
        "fn {ENTRY_FUNCTION}({}){result}",
        arguments.join(", ")
    ))))
}

/// How `ty` is written in WGSL, for messages.
pub(crate) fn wgsl_type_name(module: &Module, ty: naga::Handle<naga::Type>) -> String {
    let scalar = |s: naga::Scalar| match (s.kind, s.width) {
        (ScalarKind::Bool, _) => "bool".to_string(),
        (ScalarKind::Float, width) => format!("f{}", width * 8),
        (ScalarKind::Sint, width) => format!("i{}", width * 8),
        (ScalarKind::Uint, width) => format!("u{}", width * 8),
        (kind, _) => format!("{kind:?}").to_lowercase(),
    };
    let ty = &module.types[ty];
    match ty.inner {
        TypeInner::Scalar(s) => scalar(s),
        TypeInner::Vector { size, scalar: s } => format!("vec{}<{}>", size as u8, scalar(s)),
        TypeInner::Matrix {
            columns,
            rows,
            scalar: s,
        } => format!("mat{}x{}<{}>", columns as u8, rows as u8, scalar(s)),
        _ => ty
            .name
            .clone()
            .unwrap_or_else(|| "another type".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(source: &str) -> Result<Script, ScriptError> {
        Script::compile(source)
    }

    /// A script reads its input if it uses `d` or samples the field, and not if it only
    /// makes a shape of its own, even one that reads the grid.
    #[test]
    fn a_script_reads_its_input_only_if_it_uses_it() {
        let reads = |source: &str| {
            compile(source)
                .unwrap_or_else(|e| panic!("{e}"))
                .reads_input()
        };
        assert!(reads(
            "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.1; }"
        ));
        assert!(reads(
            "import distill::script::sample_sdf;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return sample_sdf(p + vec3<f32>(0.1)); }"
        ));
        assert!(!reads(
            "fn sdf(p: vec3<f32>, d: f32) -> f32 { return length(p) - 1.0; }"
        ));
        assert!(!reads(
            "import distill::script::voxel_size;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return length(p) - voxel_size(); }"
        ));
        // Read only by a function it calls.
        assert!(reads(
            "fn grow(d: f32) -> f32 { return d - 0.1; }
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return grow(d); }"
        ));
    }

    #[test]
    fn a_script_compiles_with_the_library() {
        compile(
            "import distill::script::sample_sdf;
             import distill::sdf::{sphere, op_smooth_union};
             import distill::noise::fbm;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 let s = sphere(p - vec3<f32>(1.0, 0.0, 0.0), 0.5);
                 return op_smooth_union(sample_sdf(p), s, 0.1) + 0.01 * fbm(p * 4.0, 3u);
             }",
        )
        .unwrap_or_else(|e| panic!("{e}"));
    }

    #[test]
    fn a_script_without_sdf_is_refused() {
        let error = compile("fn shape(p: vec3<f32>) -> f32 { return 0.0; }").unwrap_err();
        assert!(matches!(error, ScriptError::MissingEntry(None)), "{error}");
    }

    #[test]
    fn a_misshapen_sdf_is_refused_with_what_was_found() {
        let error = compile("fn sdf(p: vec3<f32>) -> f32 { return 0.0; }").unwrap_err();
        let message = error.to_string();
        assert!(
            matches!(error, ScriptError::MissingEntry(Some(_))),
            "{message}"
        );
        assert!(
            message.contains("found `fn sdf(vec3<f32>) -> f32`"),
            "{message}"
        );
    }

    /// The line and column of an error in `source`, which must not compile.
    fn error_at(source: &str) -> (u32, u32, String) {
        let error = compile(source).unwrap_err();
        let location = error
            .location()
            .unwrap_or_else(|| panic!("no location for: {error}"));
        (location.line, location.column, error.to_string())
    }

    /// Comments and blank lines, which `wesl` drops from the WGSL it hands to naga.
    const PREAMBLE: &str = "// An offset.\n// Second line.\n\nimport distill::sdf::sphere;\n\n\
                            /// Doubles.\nfn twice(x: f32) -> f32 {\n    // inside\n    \
                            return x * 2.0;\n}\n\n\n";

    #[test]
    fn a_syntax_error_is_placed_in_the_script() {
        let (line, column, message) =
            error_at("fn sdf(p: vec3<f32>, d: f32) -> f32 {\n    return d +;\n}");
        assert_eq!((line, column), (2, 15), "{message}");
        assert_eq!(message, "2:15: unexpected token `;`");
    }

    #[test]
    fn an_unknown_name_is_placed_past_comments_and_blank_lines() {
        let source = format!(
            "{PREAMBLE}fn sdf(p: vec3<f32>, d: f32) -> f32 {{\n    // comment\n    \
             let r = sphere(p, 1.0);\n    return d - nope;\n}}"
        );
        let (line, column, message) = error_at(&source);
        assert_eq!((line, column), (16, 16), "{message}");
        assert!(message.contains("`nope`"), "{message}");
    }

    #[test]
    fn a_type_error_is_placed_in_the_script() {
        let source =
            format!("{PREAMBLE}fn sdf(p: vec3<f32>, d: f32) -> f32 {{\n\n    return twice(p);\n}}");
        let (line, _, message) = error_at(&source);
        assert_eq!(line, 15, "{message}");
    }

    #[test]
    fn a_bad_library_call_is_placed_at_the_call() {
        let source = format!(
            "{PREAMBLE}fn sdf(p: vec3<f32>, d: f32) -> f32 {{\n    // one argument short\n    \
             return sphere(p);\n}}"
        );
        let (line, _, message) = error_at(&source);
        assert_eq!(line, 15, "{message}");
    }
}
