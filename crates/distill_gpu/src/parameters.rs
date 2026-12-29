//! A script's parameters: its `override` declarations, and how their values reach the GPU.
//!
//! In WGSL, an override is a constant, so each new value needs a new pipeline. Building one
//! takes the driver anywhere from milliseconds to seconds. To avoid that, scripts are rewritten
//! before they are built. Each override becomes a private variable of the same name, and the
//! entry points load its value from a uniform. One pipeline can then run with any values, and
//! steps run just as fast. A parameter only stays an override if WGSL needs it to be a constant,
//! for example as an array's size.

use std::{
    collections::{HashMap, HashSet},
    hash::{Hash, Hasher},
};

use distill_core::ModelUnit;
use naga::{ArraySize, Expression, Literal, Module, ScalarKind, TypeInner};
use wesl::syntax::{
    AddressSpace, DeclarationKind, Expression as WeslExpression, GlobalDeclaration, TranslationUnit,
};

use crate::{ScriptError, ValueUnit, script::wgsl_type_name, value_unit::millimetres};

/// The type of a parameter, which decides what values it can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParameterType {
    F32,
    I32,
    U32,
    Bool,
}

impl ParameterType {
    /// Whether a parameter of this type can have this value. Integers must be whole and in range,
    /// booleans must be 0 or 1, and floats must be finite.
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

    /// `value` as it is shown and written, for a value that this type accepts. An f32 becomes
    /// the shortest number that rounds to the same f32.
    pub(crate) fn told(self, value: f64) -> f64 {
        match self {
            Self::F32 => {
                let shortest = (value as f32).to_string();
                shortest.parse().expect("it was written as a number")
            }
            Self::I32 | Self::U32 | Self::Bool => value,
        }
    }

    /// The value with these `bits`, as WGSL writes it.
    pub(crate) fn literal(self, bits: u32) -> String {
        match self {
            // This is the shortest number that reads back as the same f32, and never -0.
            Self::F32 => format!("{:?}", f32::from_bits(bits) + 0.0),
            Self::I32 => bits.cast_signed().to_string(),
            // The `u` keeps a parameter without a written type a u32.
            Self::U32 => format!("{bits}u"),
            Self::Bool => (bits != 0).to_string(),
        }
    }

    /// The bits that hold `value` in a uniform, for a value that this type accepts.
    pub(crate) fn bits(self, value: f64) -> u32 {
        match self {
            Self::F32 => (value as f32).to_bits(),
            Self::I32 => (value as i32).cast_unsigned(),
            Self::U32 | Self::Bool => value as u32,
        }
    }

    /// WGSL code that reads a value of this type from `word`, a `u32` that holds its
    /// [`Self::bits`].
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

/// Guides for whoever sets a parameter's value, from `@min`, `@max` and `@nudge` in the script. The
/// app and its commands keep to them. The script itself can have any value written in it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Limits {
    /// The smallest value that can be set, if there is a limit.
    pub min: Option<f64>,
    /// The largest value that can be set, if there is a limit.
    pub max: Option<f64>,
    /// How much the value changes by as it is dragged.
    pub nudge: Option<f64>,
}

impl Limits {
    /// Returns what is wrong with the limits, if anything is.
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

    /// Whether a parameter of type `ty` can have these limits. Each limit must be a value that
    /// the type accepts, and a bool cannot have limits.
    pub(crate) fn suit(&self, ty: ParameterType) -> bool {
        let mut given = [self.min, self.max, self.nudge].into_iter().flatten();
        given.all(|value| ty != ParameterType::Bool && ty.accepts(value))
    }

    /// The nearest value to `value` that is within the limits.
    pub fn nearest(&self, value: f64) -> f64 {
        let value = self.min.map_or(value, |min| value.max(min));
        self.max.map_or(value, |max| value.min(max))
    }

    /// Whether `value` is within the limits.
    pub fn contain(&self, value: f64) -> bool {
        self.min.is_none_or(|min| value >= min) && self.max.is_none_or(|max| value <= max)
    }

    /// The limits as text for the user, such as "from 0 to 1" or "at least 0". This is `None` if
    /// there are none.
    pub fn in_words(&self) -> Option<String> {
        match (self.min, self.max) {
            (Some(min), Some(max)) => Some(format!("from {min} to {max}")),
            (Some(min), None) => Some(format!("at least {min}")),
            (None, Some(max)) => Some(format!("at most {max}")),
            (None, None) => None,
        }
    }
}

/// A number in a script that the user can change without editing its code, such as the height of a
/// cut.
///
/// A script declares it with `override`. The app shows a field for it, with the comment above it as
/// its description:
///
/// ```wgsl
/// // Where the base is cut flat.
/// @min(0.0) @max(1.0)
/// override height: f32 = 0.5;
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Parameter {
    /// The name that the script declares it with.
    pub name: String,
    /// The type of its value.
    pub ty: ParameterType,
    /// The value it has if none is given. This is `None` if the script works it out from other
    /// parameters.
    pub default: Option<f64>,
    /// The formula that the script works the value out with, if it is not just a number.
    pub formula: Option<String>,
    /// Whether a value must be given, because the script has none.
    pub required: bool,
    /// The names of the values 0, 1 and so on, if the user picks one of several. These come from
    /// `@choices`.
    pub choices: Vec<String>,
    /// The limits for whoever sets the value.
    pub limits: Limits,
    /// The unit that the value is in, if it is a length. The script itself always gets model units.
    pub unit: Option<ValueUnit>,
    /// What it is for, from the comment above it in the script.
    pub about: Option<String>,
}

impl Parameter {
    /// Returns an error if `value` is outside the limits.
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

    /// Returns an error if the parameter cannot take `value`.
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

/// A value for each of a script's parameters, checked and ready for the GPU.
/// [`Script::values`](crate::Script::values) makes this, and
/// [`ScriptStep::new`](crate::ScriptStep::new) takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptValues {
    /// The given values that are built into the script's pipelines.
    constants: Vec<(String, f64)>,
    /// The bits of the values that the script loads as it runs, in the order in which it loads
    /// them.
    loaded: Vec<u32>,
    /// The length of one model unit, in millimetres. The script needs it to convert real lengths
    /// that it uses, such as `mm(2.0)` or `inches(0.5)`. This is `None` if it uses none, so that
    /// changing the model's size does not run the step again.
    millimetres_per_unit: Option<f32>,
}

impl Hash for ScriptValues {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for (name, value) in &self.constants {
            // 0 and -0 are equal, so they need the same hash. Adding zero turns -0 into 0.
            (name, (value + 0.0).to_bits()).hash(state);
        }
        self.loaded.hash(state);
        self.millimetres_per_unit.map(f32::to_bits).hash(state);
    }
}

impl ScriptValues {
    /// Wraps values that have been checked, for a model whose units are `model_unit` long. `given`
    /// holds the values, each in its parameter's unit. `parameters` lists all parameters of the
    /// script, and `loaded` those that it loads as it runs. `uses_lengths` says whether the script
    /// itself uses lengths in real units.
    pub(crate) fn new(
        parameters: &[Parameter],
        loaded: &[Parameter],
        given: &[(&str, f64)],
        uses_lengths: bool,
        model_unit: Option<ModelUnit>,
    ) -> Self {
        let given = |parameter: &Parameter| {
            let given = given.iter().find(|(name, _)| *name == parameter.name);
            given.map(|&(_, value)| value)
        };
        let factor = |parameter: &Parameter| {
            let unit = parameter.unit.unwrap_or(ValueUnit::MODEL);
            unit.in_other(ValueUnit::MODEL, model_unit)
        };
        let mut constants: Vec<_> = parameters
            .iter()
            .filter(|parameter| loaded.iter().all(|loaded| loaded.name != parameter.name))
            .filter_map(|parameter| {
                let factor = factor(parameter);
                // The script holds its own default, but in the parameter's unit.
                let default = parameter.default.filter(|_| factor != 1.0);
                let value = given(parameter).or(default)?;
                Some((parameter.name.clone(), value * factor))
            })
            .collect();
        constants.sort_by(|(a, _), (b, _)| a.cmp(b));
        let value = |parameter: &Parameter| {
            let value = given(parameter).or(parameter.default);
            value.expect("a loaded parameter has a value or a default") * factor(parameter)
        };
        Self {
            constants,
            loaded: loaded
                .iter()
                .map(|parameter| parameter.ty.bits(value(parameter)))
                .collect(),
            millimetres_per_unit: uses_lengths.then(|| millimetres(model_unit)),
        }
    }

    /// How many millimetres one model unit is, for the uniform that the script reads it from.
    /// Nothing reads it in a script that uses no lengths in real units.
    pub(crate) fn millimetres_per_unit(&self) -> f32 {
        self.millimetres_per_unit.unwrap_or_default()
    }

    /// Whether a step that was built with these values can also run with `other`. Most values can
    /// change freely. Only those that WGSL needs as constants, such as the size of an array, are
    /// built in.
    pub fn share_pipelines(&self, other: &Self) -> bool {
        self.constants == other.constants
    }

    pub(crate) fn constants(&self) -> Vec<(&str, f64)> {
        self.constants
            .iter()
            .map(|(name, value)| (name.as_str(), *value))
            .collect()
    }

    /// The contents of the uniform that the script loads its values from. It is never empty,
    /// because a buffer cannot be.
    pub(crate) fn uniform(&self) -> Vec<u32> {
        let mut words = self.loaded.clone();
        words.resize(words.len().max(1).next_multiple_of(4), 0);
        words
    }
}

/// Checks that `given` only names parameters in `parameters`, that each value suits its
/// parameter's type, and that every parameter without a default has a value.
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

/// The parameters that the script `module` declares.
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
                unit: None,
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

/// The names of the overrides in the script `module` that must be built into its pipelines.
/// There are two kinds: those used by its global declarations, such as an array's size or the
/// default of another override, and those whose own default is a formula instead of a number.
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

/// Rewrites `source`, a script that compiles, so that it loads the parameters in `loaded` as it
/// runs. Each of their overrides becomes a private variable on the same line, so that errors
/// keep their line numbers. A function `distill_load_values` is added, which the entry points
/// call to fill the variables.
pub(crate) fn loading(source: &str, loaded: &[Parameter]) -> String {
    let unit: TranslationUnit = source.parse().expect("the script compiled");
    let mut script = source.to_string();
    // Edit from the last to the first, so that the positions of the earlier ones stay valid.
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

    // Pack four values into each vector, because the elements of an array in a uniform take 16
    // bytes each.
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

/// Rewrites `source`, a script that compiles, so that `values` are built into it and nothing has to
/// be set. `parameters` are all of its parameters, and `loaded` those that it loads as it runs.
pub(crate) fn built_in(
    source: &str,
    parameters: &[Parameter],
    loaded: &[Parameter],
    values: &ScriptValues,
) -> String {
    let mut script: TranslationUnit = source.parse().expect("the script compiled");
    let constants: HashMap<_, _> = values.constants().into_iter().collect();
    for node in &mut script.global_declarations {
        let GlobalDeclaration::Declaration(declaration) = node.node_mut() else {
            continue;
        };
        if declaration.kind != DeclarationKind::Override {
            continue;
        }
        let name = declaration.ident.to_string();
        // One that an `@if` leaves out is not a parameter. The compiler leaves it out here too.
        let Some(parameter) = parameters.iter().find(|parameter| parameter.name == name) else {
            continue;
        };
        let ty = parameter.ty;
        let (kind, bits) = match loaded.iter().position(|parameter| parameter.name == name) {
            // It stays a variable, as when the script runs by itself. The compiler would work out
            // formulas with a constant, and refuse one that divides by zero in a branch that is
            // not used.
            Some(i) => {
                let variable = DeclarationKind::Var(Some((AddressSpace::Private, None)));
                (variable, Some(values.loaded[i]))
            }
            // One without a value of its own keeps the formula that it has in the script.
            None => {
                let value = constants.get(name.as_str());
                (DeclarationKind::Const, value.map(|value| ty.bits(*value)))
            }
        };
        declaration.kind = kind;
        if let Some(bits) = bits {
            let value: WeslExpression = ty.literal(bits).parse().expect("it is a number");
            declaration.initializer = Some(value.into());
        }
    }
    script.to_string()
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
                    unit: None,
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
                    unit: None,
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

    /// The parameters that a script's pipelines are built with, in order.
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

    /// Values are loaded as a script runs, except those that WGSL needs in order to build it.
    #[test]
    fn only_parameters_needed_to_build_are_built_in() {
        let sdf = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - a - b - f32(c); }";
        let with = |parameters: &str| built_in(&format!("{parameters}\n{sdf}"));
        assert!(with("override a: f32; override b: f32 = 1.0; override c: u32;").is_empty());
        // `b` is worked out from `a`, but `c` is not.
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

    /// Two sets of values share pipelines unless they differ in a value that is built in. A
    /// value that is left out counts as its default.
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

    /// Changing a number keeps the compiled programs. Changing something that is compiled in, or
    /// that does not compile, does not.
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

    /// A parameter is still loaded if it is written over several lines, follows others on the
    /// same line, or is shadowed by a local variable with its name. The lines after it keep
    /// their numbers.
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
