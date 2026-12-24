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
//! `distill::sdf` and `distill::noise` for primitives, combinators and noise. Its parameters
//! are WGSL `override` declarations, set by name when the step is built.

use naga::{Expression, Literal, Module, ScalarKind, TypeInner};

use crate::shaders::{self, ShaderError};

/// The function every script defines.
pub const ENTRY_FUNCTION: &str = "sdf";

/// Appended to every script to run its `sdf`. Appended rather than prepended so errors in the
/// script keep its own line numbers.
const HOST_ENTRY: &str = include_str!("shaders/script_entry.wesl");

/// Why a script cannot run.
#[derive(Clone, Debug, thiserror::Error)]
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
    #[error("parameter `{0}` has an `@id`; scripts set parameters by name, so leave the `@id` out")]
    ParameterId(String),
    #[error("parameter `{name}` is {ty}; parameters must be f32, i32, u32 or bool")]
    UnsupportedParameter { name: String, ty: String },
    /// The GPU refused the step. Checks before it should have caught any mistake in the
    /// script or its values, so this is a bug in distill or the driver.
    #[error("the GPU refused the script: {0}")]
    Pipeline(String),
}

/// The type of a script parameter, which decides the values it takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParameterType {
    F32,
    I32,
    U32,
    Bool,
}

impl ParameterType {
    /// Whether `value` can be given for a parameter of this type: integers must be whole and
    /// in range, booleans 0 or 1, and floats finite in f32.
    pub fn accepts(self, value: f64) -> bool {
        match self {
            Self::F32 => (value as f32).is_finite(),
            Self::I32 => {
                value.fract() == 0.0 && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&value)
            }
            Self::U32 => value.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&value),
            Self::Bool => value == 0.0 || value == 1.0,
        }
    }
}

impl std::fmt::Display for ParameterType {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Self::F32 => "f32",
            Self::I32 => "i32",
            Self::U32 => "u32",
            Self::Bool => "bool",
        })
    }
}

impl ScriptError {
    /// Where in the script the error is, for compile errors in the script's own code.
    pub fn location(&self) -> Option<crate::SourceLocation> {
        match self {
            Self::Shader(error) => error.location,
            _ => None,
        }
    }
}

/// A script parameter: an `override` declaration in the script.
#[derive(Clone, Debug, PartialEq)]
pub struct Parameter {
    pub name: String,
    pub ty: ParameterType,
    /// The value it takes when none is given, if it has one written as a plain number.
    pub default: Option<f64>,
    /// Whether it has no default, so a value must be given.
    pub required: bool,
}

/// A script that compiled and validated, ready to build steps from.
#[derive(Clone, Debug)]
pub struct Script {
    /// With the entry points that run it.
    pub(crate) module: Module,
    parameters: Vec<Parameter>,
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
        let alone = shaders::compile_source(source)?;
        check_entry(&alone)?;
        let reads_input = reads_input(&alone);

        let module = shaders::compile_source(&format!("{source}\n{HOST_ENTRY}"))?;
        let parameters = parameters(&module)?;
        Ok(Self {
            module,
            parameters,
            reads_input,
        })
    }

    /// Whether its `sdf` reads its input, `d` or the field through `sample_sdf`: a script
    /// that makes a shape of its own asks nothing of the field before it.
    pub fn reads_input(&self) -> bool {
        self.reads_input
    }

    pub fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }

    /// Checks that `values` name only this script's parameters, suit their types and cover
    /// those without a default.
    pub fn check_values(&self, values: &[(&str, f64)]) -> Result<(), ScriptError> {
        for &(name, value) in values {
            let Some(parameter) = self.parameters.iter().find(|p| p.name == name) else {
                return Err(ScriptError::UnknownParameter(name.to_string()));
            };
            if !parameter.ty.accepts(value) {
                return Err(ScriptError::InvalidValue {
                    name: name.to_string(),
                    ty: parameter.ty,
                    value,
                });
            }
        }
        match self
            .parameters
            .iter()
            .find(|p| p.required && !values.iter().any(|(name, _)| *name == p.name))
        {
            Some(missing) => Err(ScriptError::MissingParameter(missing.name.clone())),
            None => Ok(()),
        }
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
fn wgsl_type_name(module: &Module, ty: naga::Handle<naga::Type>) -> String {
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

/// The script's `override` declarations. The library modules declare none, so every
/// override in the compiled module is the script's own.
fn parameters(module: &Module) -> Result<Vec<Parameter>, ScriptError> {
    module
        .overrides
        .iter()
        .filter_map(|(_, o)| Some((o.name.clone()?, o)))
        .map(|(name, o)| {
            if o.id.is_some() {
                return Err(ScriptError::ParameterId(name));
            }
            let ty = match module.types[o.ty].inner {
                TypeInner::Scalar(s) => match (s.kind, s.width) {
                    (ScalarKind::Float, 4) => Some(ParameterType::F32),
                    (ScalarKind::Sint, 4) => Some(ParameterType::I32),
                    (ScalarKind::Uint, 4) => Some(ParameterType::U32),
                    (ScalarKind::Bool, _) => Some(ParameterType::Bool),
                    _ => None,
                },
                _ => None,
            };
            let Some(ty) = ty else {
                return Err(ScriptError::UnsupportedParameter {
                    name,
                    ty: wgsl_type_name(module, o.ty),
                });
            };
            let default = o
                .init
                .and_then(|init| match module.global_expressions[init] {
                    Expression::Literal(literal) => literal_value(literal),
                    _ => None,
                });
            Ok(Parameter {
                name,
                ty,
                default,
                required: o.init.is_none(),
            })
        })
        .collect()
}

fn literal_value(literal: Literal) -> Option<f64> {
    Some(match literal {
        Literal::F64(v) => v,
        Literal::F32(v) => v.into(),
        Literal::U32(v) => v.into(),
        Literal::I32(v) => v.into(),
        Literal::Bool(v) => f64::from(u8::from(v)),
        Literal::AbstractFloat(v) => v,
        Literal::AbstractInt(v) => v as f64,
        _ => return None,
    })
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
    fn parameters_are_listed_with_their_defaults() {
        let script = compile(
            "override amount: f32 = 0.25;
             override count: u32;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount * f32(count); }",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            script.parameters(),
            [
                Parameter {
                    name: "amount".into(),
                    ty: ParameterType::F32,
                    default: Some(0.25),
                    required: false
                },
                Parameter {
                    name: "count".into(),
                    ty: ParameterType::U32,
                    default: None,
                    required: true
                },
            ]
        );
    }

    #[test]
    fn values_must_name_parameters_and_cover_required_ones() {
        let script = compile(
            "override amount: f32 = 0.25;
             override count: u32;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount * f32(count); }",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(script.check_values(&[("count", 2.0)]).is_ok());
        assert!(matches!(
            script.check_values(&[("amount", 1.0)]),
            Err(ScriptError::MissingParameter(name)) if name == "count"
        ));
        assert!(matches!(
            script.check_values(&[("count", 2.0), ("amout", 1.0)]),
            Err(ScriptError::UnknownParameter(name)) if name == "amout"
        ));
        for value in [-1.0, 2.5, f64::NAN, 5e9] {
            assert!(
                matches!(
                    script.check_values(&[("count", value)]),
                    Err(ScriptError::InvalidValue { .. })
                ),
                "count = {value}"
            );
        }
        for value in [f64::INFINITY, 1e39] {
            assert!(
                script
                    .check_values(&[("count", 1.0), ("amount", value)])
                    .is_err(),
                "amount = {value}"
            );
        }
    }

    #[test]
    fn values_must_suit_the_type() {
        use ParameterType::*;
        assert!(F32.accepts(-0.5) && !F32.accepts(f64::NAN) && !F32.accepts(1e39));
        assert!(I32.accepts(-3.0) && !I32.accepts(0.5) && !I32.accepts(3e9));
        assert!(U32.accepts(3e9) && !U32.accepts(-1.0) && !U32.accepts(5e9));
        assert!(Bool.accepts(0.0) && Bool.accepts(1.0) && !Bool.accepts(2.0));
    }

    #[test]
    fn parameters_have_their_types() {
        let script = compile(
            "override a: f32 = 1.0;
             override b: i32 = -2;
             override c: u32 = 3u;
             override e: bool = true;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 return select(d, d * a + f32(b) + f32(c), e);
             }",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let types: Vec<_> = script
            .parameters()
            .iter()
            .map(|p| (p.ty, p.default))
            .collect();
        use ParameterType::*;
        assert_eq!(
            types,
            [
                (F32, Some(1.0)),
                (I32, Some(-2.0)),
                (U32, Some(3.0)),
                (Bool, Some(1.0))
            ]
        );
    }

    #[test]
    fn a_parameter_with_an_id_is_refused() {
        let error = compile(
            "@id(3) override amount: f32 = 1.0;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return d * amount; }",
        )
        .unwrap_err();
        assert!(
            matches!(&error, ScriptError::ParameterId(name) if name == "amount"),
            "{error}"
        );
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
