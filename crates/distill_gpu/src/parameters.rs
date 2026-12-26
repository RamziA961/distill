//! A script's parameters: its `override` declarations, and how their values reach the GPU.
//!
//! An override is a constant: a pipeline is built for one value of it, which takes the
//! driver from milliseconds to seconds. So a script is rewritten before it is built, each
//! override becoming a private variable of the same name that the entry points load from a
//! uniform, and one pipeline runs with any values. Steps run as fast either way. Only a
//! parameter WGSL needs as a constant, such as an array's size, stays an override.

use std::{
    collections::HashSet,
    hash::{Hash, Hasher},
};

use naga::{ArraySize, Expression, Literal, Module, ScalarKind, TypeInner};
use wesl::syntax::{DeclarationKind, GlobalDeclaration, TranslationUnit};

use crate::{ScriptError, script::wgsl_type_name};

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

    /// `value`, which this type accepts, as it is told and written: an f32 as the shortest
    /// number that is the same f32.
    pub(crate) fn told(self, value: f64) -> f64 {
        match self {
            Self::F32 => {
                let shortest = (value as f32).to_string();
                shortest.parse().expect("it was written as a number")
            }
            Self::I32 | Self::U32 | Self::Bool => value,
        }
    }

    /// The bits a uniform holds `value`, which this type accepts, as.
    fn bits(self, value: f64) -> u32 {
        match self {
            Self::F32 => (value as f32).to_bits(),
            Self::I32 => (value as i32).cast_unsigned(),
            Self::U32 | Self::Bool => value as u32,
        }
    }

    /// WGSL reading a value of this type from `word`, a `u32` holding its [`Self::bits`].
    fn read(self, word: &str) -> String {
        match self {
            Self::F32 | Self::I32 => format!("bitcast<{self}>({word})"),
            Self::U32 => word.to_string(),
            Self::Bool => format!("{word} != 0u"),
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

/// What guides whoever sets a parameter's value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Limits {
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// What it changes by as it is dragged.
    pub nudge: Option<f64>,
}

impl Limits {
    /// What is wrong with them, if anything is.
    pub(crate) fn check(&self) -> Result<(), &'static str> {
        if let (Some(min), Some(max)) = (self.min, self.max)
            && min > max
        {
            return Err("`@min` is more than `@max`");
        }
        match self.nudge {
            Some(nudge) if nudge <= 0.0 => Err("`@nudge` is to be more than 0"),
            _ => Ok(()),
        }
    }

    /// Whether a parameter of type `ty` can have them: each is a value it takes, and a bool
    /// has none.
    pub(crate) fn suit(&self, ty: ParameterType) -> bool {
        let mut given = [self.min, self.max, self.nudge].into_iter().flatten();
        given.all(|value| ty != ParameterType::Bool && ty.accepts(value))
    }

    /// `value`, or the nearest to it within them.
    pub fn nearest(&self, value: f64) -> f64 {
        let value = self.min.map_or(value, |min| value.max(min));
        self.max.map_or(value, |max| value.min(max))
    }

    pub fn contain(&self, value: f64) -> bool {
        self.min.is_none_or(|min| value >= min) && self.max.is_none_or(|max| value <= max)
    }

    /// "from 0 to 1", "at least 0" or "at most 1", if there are any.
    pub fn in_words(&self) -> Option<String> {
        match (self.min, self.max) {
            (Some(min), Some(max)) => Some(format!("from {min} to {max}")),
            (Some(min), None) => Some(format!("at least {min}")),
            (None, Some(max)) => Some(format!("at most {max}")),
            (None, None) => None,
        }
    }
}

/// A script parameter: an `override` declaration in the script.
#[derive(Clone, Debug, PartialEq)]
pub struct Parameter {
    pub name: String,
    pub ty: ParameterType,
    /// The value it takes when none is given, if it is a number or comes to one without any
    /// other parameter.
    pub default: Option<f64>,
    /// How the script works its value out, if it is not written as a number.
    pub formula: Option<String>,
    /// Whether it has no default, so a value must be given.
    pub required: bool,
    /// What the values 0, 1 and on are called, if it is a choice between them.
    pub choices: Vec<String>,
    /// How far it is set, though the script may hold any value.
    pub limits: Limits,
    /// What the comment above it says it is.
    pub about: Option<String>,
}

impl Parameter {
    /// Refuses `value` if it is past the limits.
    pub(crate) fn check_limits(&self, value: f64) -> Result<(), ScriptError> {
        match self.limits.in_words() {
            Some(limits) if !self.limits.contain(value) => Err(ScriptError::PastLimits {
                name: self.name.clone(),
                limits,
                value,
            }),
            _ => Ok(()),
        }
    }

    /// Refuses `value` if it is not one this takes.
    pub(crate) fn check(&self, value: f64) -> Result<(), ScriptError> {
        let name = || self.name.clone();
        if !self.ty.accepts(value) {
            return Err(ScriptError::InvalidValue {
                name: name(),
                ty: self.ty,
                value,
            });
        }
        if !self.choices.is_empty() && !(0.0..self.choices.len() as f64).contains(&value) {
            let choices = self.choices.iter().enumerate();
            let choices: Vec<_> = choices.map(|(i, name)| format!("{i} ({name})")).collect();
            return Err(ScriptError::NotAChoice {
                name: name(),
                choices: choices.join(" or "),
                value,
            });
        }
        Ok(())
    }
}

/// Values for a script's parameters, as [`crate::Script::values`] checked them.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptValues {
    /// Those built into the script's pipelines, where given.
    constants: Vec<(String, f64)>,
    /// The bits of those it loads as it runs, in the order it does.
    loaded: Vec<u32>,
}

impl Hash for ScriptValues {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for (name, value) in &self.constants {
            // Added to, as 0 and -0 are equal.
            (name, (value + 0.0).to_bits()).hash(state);
        }
        self.loaded.hash(state);
    }
}

impl ScriptValues {
    /// `given`, checked, for a script that loads `loaded` as it runs.
    pub(crate) fn new(loaded: &[Parameter], given: &[(&str, f64)]) -> Self {
        let mut constants: Vec<_> = given
            .iter()
            .filter(|(name, _)| loaded.iter().all(|parameter| parameter.name != *name))
            .map(|&(name, value)| (name.to_string(), value))
            .collect();
        constants.sort_by(|(a, _), (b, _)| a.cmp(b));
        let value = |parameter: &Parameter| {
            let given = given.iter().find(|(name, _)| *name == parameter.name);
            given
                .map(|&(_, value)| value)
                .or(parameter.default)
                .expect("a loaded parameter has a value or a default")
        };
        Self {
            constants,
            loaded: loaded
                .iter()
                .map(|parameter| parameter.ty.bits(value(parameter)))
                .collect(),
        }
    }

    /// Whether the pipelines built for these values run `other` too.
    pub fn share_pipelines(&self, other: &Self) -> bool {
        self.constants == other.constants
    }

    pub(crate) fn constants(&self) -> Vec<(&str, f64)> {
        self.constants
            .iter()
            .map(|(name, value)| (name.as_str(), *value))
            .collect()
    }

    /// What the uniform the script loads its values from holds: never empty, as a buffer
    /// may not be.
    pub(crate) fn uniform(&self) -> Vec<u32> {
        let mut words = self.loaded.clone();
        words.resize(words.len().max(1).next_multiple_of(4), 0);
        words
    }
}

/// Checks that `given` names only `parameters`, suits their types and covers those without
/// a default.
pub(crate) fn check(parameters: &[Parameter], given: &[(&str, f64)]) -> Result<(), ScriptError> {
    for &(name, value) in given {
        let Some(parameter) = parameters.iter().find(|p| p.name == name) else {
            return Err(ScriptError::UnknownParameter(name.to_string()));
        };
        parameter.check(value)?;
    }
    let missing = parameters
        .iter()
        .find(|p| p.required && given.iter().all(|(name, _)| *name != p.name));
    match missing {
        Some(missing) => Err(ScriptError::MissingParameter(missing.name.clone())),
        None => Ok(()),
    }
}

/// The parameters `module`, a script, declares.
pub(crate) fn declared(module: &Module) -> Result<Vec<Parameter>, ScriptError> {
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
                })
                .map(|value| ty.told(value));
            Ok(Parameter {
                name,
                ty,
                default,
                formula: None,
                required: o.init.is_none(),
                choices: Vec::new(),
                limits: Limits::default(),
                about: None,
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

/// The names of the overrides of `module`, a script, that its pipelines must be built with:
/// those its global declarations use, such as an array's size or another override's
/// default, and those whose own default is worked out rather than written as a number.
pub(crate) fn needed_to_build(module: &Module) -> HashSet<&str> {
    let used = module
        .global_expressions
        .iter()
        .filter_map(|(_, expression)| match expression {
            Expression::Override(handle) => Some(&module.overrides[*handle]),
            _ => None,
        });
    let sizes = module.types.iter().filter_map(|(_, ty)| match ty.inner {
        TypeInner::Array {
            size: ArraySize::Pending(handle),
            ..
        } => Some(&module.overrides[handle]),
        _ => None,
    });
    let worked_out = module.overrides.iter().map(|(_, o)| o).filter(|o| {
        o.init
            .is_some_and(|init| !matches!(module.global_expressions[init], Expression::Literal(_)))
    });
    used.chain(sizes)
        .chain(worked_out)
        .filter_map(|o| o.name.as_deref())
        .collect()
}

/// `source`, a script that compiles, with each override in `loaded` made a private variable
/// on the same line, so errors keep theirs, and `distill_load_values`, which the entry points
/// call to fill them.
pub(crate) fn loading(source: &str, loaded: &[Parameter]) -> String {
    let unit: TranslationUnit = source.parse().expect("the script compiled");
    let mut script = source.to_string();
    // From the last, so the places of those before stay as they are.
    for node in unit.global_declarations.iter().rev() {
        let GlobalDeclaration::Declaration(declaration) = node.node() else {
            continue;
        };
        let name = declaration.ident.to_string();
        let Some(parameter) = loaded.iter().find(|parameter| parameter.name == name) else {
            continue;
        };
        if declaration.kind == DeclarationKind::Override {
            let place = node.span().range();
            let lines = "\n".repeat(source[place.clone()].matches('\n').count());
            let variable = format!("var<private> {name}: {};{lines}", parameter.ty);
            script.replace_range(place, &variable);
        }
    }

    // Four to a vector, as a uniform's array elements take 16 bytes each.
    let uniform = if loaded.is_empty() {
        String::new()
    } else {
        format!(
            "@group(3) @binding(4) var<uniform> distill_values: array<vec4<u32>, {}>;",
            loaded.len().div_ceil(4)
        )
    };
    let assignments: String = loaded
        .iter()
        .enumerate()
        .map(|(i, parameter)| {
            let word = format!("distill_values[{}][{}]", i / 4, i % 4);
            format!("    {} = {};\n", parameter.name, parameter.ty.read(&word))
        })
        .collect();
    format!("{script}\n{uniform}\nfn distill_load_values() {{\n{assignments}}}\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Script;

    fn compile(source: &str) -> Result<Script, ScriptError> {
        Script::compile(source)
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
                    formula: None,
                    required: false,
                    choices: Vec::new(),
                    limits: Limits::default(),
                    about: None,
                },
                Parameter {
                    name: "count".into(),
                    ty: ParameterType::U32,
                    default: None,
                    formula: None,
                    required: true,
                    choices: Vec::new(),
                    limits: Limits::default(),
                    about: None,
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
        assert!(script.values(&[("count", 2.0)]).is_ok());
        assert!(matches!(
            script.values(&[("amount", 1.0)]),
            Err(ScriptError::MissingParameter(name)) if name == "count"
        ));
        assert!(matches!(
            script.values(&[("count", 2.0), ("amout", 1.0)]),
            Err(ScriptError::UnknownParameter(name)) if name == "amout"
        ));
        for value in [-1.0, 2.5, f64::NAN, 5e9] {
            assert!(
                matches!(
                    script.values(&[("count", value)]),
                    Err(ScriptError::InvalidValue { .. })
                ),
                "count = {value}"
            );
        }
        for value in [f64::INFINITY, 1e39] {
            assert!(
                script.values(&[("count", 1.0), ("amount", value)]).is_err(),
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

    /// The parameters of a script that its pipelines are built with, in order.
    fn built_in(source: &str) -> Vec<&'static str> {
        let script = compile(source).unwrap_or_else(|e| panic!("{e}"));
        let names = ["a", "b", "c"];
        let given = names.map(|name| (name, 1.0));
        let values = script.values(&given).unwrap_or_else(|e| panic!("{e}"));
        let constants = values.constants();
        names
            .into_iter()
            .filter(|name| constants.iter().any(|(constant, _)| constant == name))
            .collect()
    }

    /// Values are loaded as a script runs, but for those WGSL needs to build it.
    #[test]
    fn only_parameters_needed_to_build_are_built_in() {
        let sdf = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - a - b - f32(c); }";
        let with = |parameters: &str| built_in(&format!("{parameters}\n{sdf}"));
        assert!(with("override a: f32; override b: f32 = 1.0; override c: u32;").is_empty());
        // `b` is worked out from `a`, and `c` is not.
        assert_eq!(
            with("override a: f32; override b: f32 = a * 2.0; override c: u32;"),
            ["a", "b"]
        );
        assert_eq!(
            with(
                "override a: f32; override b: f32; override c: u32;
                 var<workgroup> scratch: array<f32, c>;"
            ),
            ["c"]
        );
    }

    /// Values share pipelines unless they differ in one that is built in. A value left out
    /// is its default.
    #[test]
    fn values_share_pipelines_unless_built_in() {
        let script = compile(
            "override size: u32 = 1u; override amount: f32 = 0.5;
             var<workgroup> scratch: array<f32, size>;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let values = |given: &[(&str, f64)]| script.values(given).unwrap();
        let first = values(&[("size", 2.0)]);
        assert_eq!(first, values(&[("amount", 0.5), ("size", 2.0)]));

        let amount = values(&[("size", 2.0), ("amount", 0.7)]);
        assert_ne!(first, amount);
        assert!(first.share_pipelines(&amount));
        assert!(!first.share_pipelines(&values(&[("size", 3.0)])));
    }

    /// A number changed keeps the programs; what is compiled in, or does not compile, does not.
    #[test]
    fn numbers_loaded_change_without_compiling() {
        let source = "override size: u32 = 1u; override amount: f32 = 0.5;
             override count: u32; override bare = 1.0;
             var<workgroup> scratch: array<f32, size>;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount * bare * f32(count); }";
        let script = compile(source).unwrap_or_else(|e| panic!("{e}"));
        let with = |from: &str, to: &str| script.with_numbers_of(&source.replace(from, to));
        for (from, to) in [
            ("0.5", "-0.1"),
            ("0.5", "2e3"),
            ("bare = 1.0", "bare = 3.5"),
        ] {
            let same = with(from, to).unwrap_or_else(|| panic!("{to}"));
            assert!(same.shares_programs(&script));
            let compiled = compile(&source.replace(from, to)).unwrap();
            assert_eq!(same.parameters(), compiled.parameters());
            assert_eq!(same.loaded(), compiled.loaded());
        }
        for (from, to) in [
            ("1u", "2u"),
            ("0.5", "0.5 * 2.0"),
            ("0.5", "true"),
            ("0.5", "1e39"),
            ("bare = 1.0", "bare = 1"),
            ("count: u32", "count: u32 = 3"),
            ("d -", "d +"),
            ("amount:", "amout:"),
        ] {
            assert!(with(from, to).is_none(), "{to}");
        }
    }

    /// A parameter written over several lines, or after others on one, or shadowed by a
    /// local of its name, is still loaded, and the lines after it stay where they were.
    #[test]
    fn a_rewritten_script_keeps_its_lines() {
        let source = "override a: f32 = 1.0; override b: f32 =\n    2.0;\n\
                      fn sdf(p: vec3<f32>, d: f32) -> f32 {\n    let a = a + b;\n    return a;\n}";
        let script = compile(source).unwrap_or_else(|e| panic!("{e}"));
        let rewritten = loading(source, script.parameters());
        assert!(!rewritten.contains("override"), "{rewritten}");
        let line = |text: &str| text.lines().position(|line| line.contains("fn sdf"));
        assert_eq!(line(&rewritten), line(source));
    }
}
