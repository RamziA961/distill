//! Reads and changes the values in a script's text. The text is the only place where the values of
//! its parameters are stored, so when the user drags a number, the script is rewritten.
//!
//! Everything that shows or changes a value uses this module. It reads each declaration separately,
//! so the values can still be shown while the user is in the middle of an edit, when the rest of
//! the script does not compile. Whether a script is correct is up to the compiler. This module only
//! assumes so when the script reads the same, to the compiler, as one that has already compiled.

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
};

use distill_core::ModelUnit;
use wesl::syntax::{Expression, ExpressionNode, LiteralExpression, TranslationUnit, UnaryOperator};
use wgsl_parse::lexer::{Lexer, Token};

use crate::{
    Limits, Parameter, ParameterType, Script, ScriptError, ValueUnit,
    attributes::{self, Said},
    modules::{Modules, full_name},
};

/// Why a value could not be written into a script. The app shows this to the user.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum SetValueError {
    #[error(transparent)]
    Script(#[from] ScriptError),
    #[error("parameter `{name}` is worked out as `{formula}`, so change it in the script")]
    Formula { name: String, formula: String },
    #[error("parameter `{0}` has no unit; put `@unit(mm)` or another before it in the script")]
    NoUnit(String),
}

/// The value of a parameter, as given in its declaration.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    /// There is no value, so the step needs one.
    Missing,
    Number(Number),
    /// Anything other than a number, as it is written.
    Formula(String),
}

/// A number, or `true` or `false`, and the type that it is written as, if it shows one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Number {
    value: f64,
    ty: NumberType,
}

/// The kinds of number that WGSL distinguishes by how they are written.
#[derive(Clone, Copy, Debug, PartialEq)]
enum NumberType {
    Whole,
    Float,
    Exactly(ParameterType),
}

impl Number {
    fn of(expression: &ExpressionNode) -> Option<Self> {
        use NumberType::{Exactly, Float, Whole};
        let (value, ty) = match expression.node() {
            Expression::Literal(literal) => match *literal {
                LiteralExpression::Bool(value) => {
                    (f64::from(u8::from(value)), Exactly(ParameterType::Bool))
                }
                LiteralExpression::AbstractInt(value) => (value as f64, Whole),
                LiteralExpression::AbstractFloat(value) => (value, Float),
                LiteralExpression::I32(value) => (value.into(), Exactly(ParameterType::I32)),
                LiteralExpression::U32(value) => (value.into(), Exactly(ParameterType::U32)),
                LiteralExpression::F32(value) => {
                    let ty = ParameterType::F32;
                    (ty.told(value.into()), Exactly(ty))
                }
                _ => return None,
            },
            Expression::Unary(unary) if unary.operator == UnaryOperator::Negation => {
                let Expression::Literal(_) = unary.operand.node() else {
                    return None;
                };
                let Self { value, ty } = Self::of(&unary.operand)?;
                if ty == Exactly(ParameterType::Bool) || ty == Exactly(ParameterType::U32) {
                    return None;
                }
                (-value, ty)
            }
            _ => return None,
        };
        Some(Self { value, ty })
    }
}

impl NumberType {
    /// The type of a parameter whose declaration has no type, only this kind of number.
    fn alone(self) -> ParameterType {
        match self {
            Self::Whole => ParameterType::I32,
            Self::Float => ParameterType::F32,
            Self::Exactly(ty) => ty,
        }
    }
}

/// The declaration of a parameter in a script.
struct Declared {
    said: Said,
    /// The position of the whole declaration, including its attributes.
    place: Range<usize>,
    /// The parameter's type, if the script gives it. It does not if the type follows from a
    /// formula, or is imported.
    ty: Option<ParameterType>,
    value: Value,
    /// The position after its name and type.
    head_end: usize,
    /// The position of its value, or where the value would go.
    value_at: Range<usize>,
}

impl Declared {
    /// Turns this into the parameter, given that its type is `ty`.
    fn parameter(self, ty: ParameterType) -> Parameter {
        let Said {
            name,
            about,
            choices,
            limits,
            unit,
        } = self.said;
        let required = self.value == Value::Missing;
        let (default, formula) = match self.value {
            Value::Missing => (None, None),
            Value::Number(number) => {
                let value = number.value;
                let told = if ty.accepts(value) {
                    ty.told(value)
                } else {
                    value
                };
                (Some(told), None)
            }
            Value::Formula(formula) => (None, Some(formula)),
        };
        Parameter {
            name,
            ty,
            default,
            formula,
            required,
            choices,
            limits,
            unit,
            about,
        }
    }
}

/// The position of a declaration in a script.
struct Place {
    /// The start of the declaration, including its attributes.
    start: usize,
    /// The end of the declaration, including its semicolon.
    end: usize,
    head_end: usize,
}

/// The parameters that `source` declares, in order. Any that cannot be read are left out.
fn declared(source: &str) -> Vec<Declared> {
    let tokens = tokens(source);
    let aliases = Aliases::of(&tokens);
    let places = places(&tokens).into_iter();
    places
        .filter_map(|place| read(source, &place, &aliases))
        .collect()
}

/// The names that a script gives to types with `alias`, each with the type it stands for.
struct Aliases(HashMap<String, String>);

impl Aliases {
    fn of(tokens: &[Spanned]) -> Self {
        let aliases = tokens.windows(5).filter_map(|tokens| match tokens {
            [
                (_, Token::KwAlias, _),
                (_, Token::Ident(name), _),
                (_, Token::SymEqual, _),
                (_, Token::Ident(ty), _),
                (_, Token::SymSemicolon, _),
            ] => Some((name.clone(), ty.clone())),
            _ => None,
        });
        Self(aliases.collect())
    }

    /// The type that `name` stands for, if a parameter can have that type.
    fn meant_by(&self, name: &str) -> Option<ParameterType> {
        let mut name = name;
        // This needs at most as many steps as there are names, unless the aliases form a loop.
        for _ in 0..=self.0.len() {
            match name {
                "f32" => return Some(ParameterType::F32),
                "i32" => return Some(ParameterType::I32),
                "u32" => return Some(ParameterType::U32),
                "bool" => return Some(ParameterType::Bool),
                _ => name = self.0.get(name)?,
            }
        }
        None
    }
}

/// A token, with the positions where it starts and ends.
pub(crate) type Spanned = (usize, Token, usize);

/// The tokens of `source`, with the positions where each starts and ends. Anything that is not a
/// token is skipped.
pub(crate) fn tokens(source: &str) -> Vec<Spanned> {
    let mut tokens = Vec::new();
    let mut from = 0;
    while from < source.len() {
        let mut stopped = None;
        for token in Lexer::new(&source[from..]) {
            match token {
                Ok((start, token, end)) => tokens.push((from + start, token, from + end)),
                Err((_, _, end)) => stopped = Some(from + end),
            }
        }
        // The lexer stops at anything it does not know.
        from = match stopped {
            Some(end) if end > from => end,
            _ => break,
        };
    }
    tokens
}

/// The positions at which `tokens` declare parameters.
fn places(tokens: &[Spanned]) -> Vec<Place> {
    let mut places = Vec::new();
    let mut attributes = None;
    let mut open: Option<Place> = None;
    let mut in_head = false;
    for &(start, ref token, end) in tokens {
        match token {
            Token::KwOverride => {
                open = Some(Place {
                    start: attributes.take().unwrap_or(start),
                    end,
                    head_end: end,
                });
                in_head = true;
                continue;
            }
            Token::SymAttr => attributes = attributes.or(Some(start)),
            Token::SymSemicolon | Token::SymBraceLeft | Token::SymBraceRight | Token::KwFn => {
                if let Some(place) = open.take()
                    && *token == Token::SymSemicolon
                {
                    places.push(Place { end, ..place });
                }
                attributes = None;
            }
            Token::SymEqual => in_head = false,
            _ => {}
        }
        if in_head && let Some(place) = &mut open {
            place.head_end = end;
        }
    }
    places
}

/// Reads the declaration at `place` in `source`, without the rest of the script.
fn read(source: &str, place: &Place, aliases: &Aliases) -> Option<Declared> {
    let unit: TranslationUnit = source[place.start..place.end].parse().ok()?;
    let (_, declaration) = attributes::overrides(&unit).next()?;
    let mut said = Said::of(source, place.start, place.start, declaration);
    let (value, value_at) = match &declaration.initializer {
        None => (Value::Missing, place.head_end..place.head_end),
        Some(value) => {
            let Range { start, end } = value.span().range();
            let at = place.start + start..place.start + end;
            let value = match Number::of(value) {
                Some(number) => Value::Number(number),
                None => Value::Formula(source[at.clone()].trim().to_string()),
            };
            (value, at)
        }
    };
    let ty = match (&declaration.ty, &value) {
        (Some(ty), _) => aliases.meant_by(&ty.to_string()),
        (None, Value::Number(number)) => Some(number.ty.alone()),
        (None, _) => None,
    };
    if said.is_err() {
        // If its attributes are wrong, the compiler reports that.
        said = Ok(Said {
            name: declaration.ident.to_string(),
            about: None,
            choices: Vec::new(),
            limits: Limits::default(),
            unit: None,
        });
    }
    Some(Declared {
        said: said.ok()?,
        place: place.start..place.end,
        ty,
        value,
        head_end: place.head_end,
        value_at,
    })
}

/// The parameters that `source`, a script or a module, declares, even if it does not compile at the
/// moment.
///
/// If the text does not say what type a parameter has, it is looked up in `known`, the parameters of
/// the last version that did compile. If it is not there either, the parameter is left out.
pub fn read_parameters(source: &str, known: &[Parameter]) -> Vec<Parameter> {
    let known = |name: &str| {
        let mut parameters = known.iter();
        Some(parameters.find(|parameter| parameter.name == name)?.ty)
    };
    let parameters = declared(source).into_iter().filter_map(|declared| {
        let ty = declared.ty.or_else(|| known(&declared.said.name))?;
        Some(declared.parameter(ty))
    });
    parameters.collect()
}

/// Changes the value of the parameter `name` in `source`, the text of a script or a module, and
/// leaves everything else as it was. Returns the changed text. `modules` are those that it can
/// import from. If `source` is one of them, `module` is its name.
///
/// This fails if the value is outside the parameter's limits, or if the script works it out with a
/// formula, which only an edit can change.
pub fn set_value(
    source: &str,
    modules: &Modules,
    module: Option<&str>,
    name: &str,
    value: f64,
) -> Result<String, SetValueError> {
    let declared = find(source, name)?;
    if let Value::Formula(formula) = declared.value {
        return Err(SetValueError::Formula {
            name: name.to_string(),
            formula,
        });
    }
    Ok(write(
        source,
        modules,
        module,
        declared,
        value,
        Parameter::check_limits,
    )?)
}

/// Changes the unit of the parameter `name` in the text of a script, for example from millimetres
/// to inches. Its value and limits are converted, so the model stays the same. `model_unit` is how
/// long a unit of the model is.
///
/// This works even if the parameter has no value, or one outside its limits.
pub fn set_unit(
    source: &str,
    name: &str,
    unit: ValueUnit,
    model_unit: Option<ModelUnit>,
) -> Result<String, SetValueError> {
    let declared = find(source, name)?;
    let before = declared.said.unit;
    let before = before.ok_or_else(|| SetValueError::NoUnit(name.to_string()))?;
    let convert = |value| before.convert(value, unit, model_unit);
    let Range { start, end } = declared.place;
    let mut declaration = source[start..end].to_string();
    match declared.value {
        Value::Missing => {}
        Value::Number(number) => {
            let place = declared.value_at.start - start..declared.value_at.end - start;
            let ty = ParameterType::F32;
            let value = ty.literal(ty.bits(convert(number.value)));
            declaration.replace_range(place, &value);
        }
        Value::Formula(formula) => {
            return Err(SetValueError::Formula {
                name: name.to_string(),
                formula,
            });
        }
    }
    let mut written = source.to_string();
    if before != unit {
        written.replace_range(
            start..end,
            &attributes::with_unit(&declaration, unit, convert),
        );
    }
    Ok(written)
}

/// Does the same as [`set_value`], but without its rules: it also replaces a formula, and accepts a
/// value outside the limits.
pub fn replace_value(source: &str, name: &str, value: f64) -> Result<String, ScriptError> {
    let modules = Modules::default();
    write(
        source,
        &modules,
        None,
        find(source, name)?,
        value,
        |_, _| Ok(()),
    )
}

fn find(source: &str, name: &str) -> Result<Declared, ScriptError> {
    let mut parameters = declared(source).into_iter();
    parameters
        .find(|declared| declared.said.name == name)
        .ok_or_else(|| ScriptError::UnknownParameter(name.to_string()))
}

/// Writes `value` as the value of the parameter `declared` in `source`, if the parameter can
/// take it and `check` accepts it.
fn write(
    source: &str,
    modules: &Modules,
    module: Option<&str>,
    declared: Declared,
    value: f64,
    check: impl Fn(&Parameter, f64) -> Result<(), ScriptError>,
) -> Result<String, ScriptError> {
    let ty = match declared.ty {
        Some(ty) => ty,
        // Only the compiler can tell what type this is.
        None => {
            let name = &declared.said.name;
            let parameters = match module {
                Some(module) => modules.parameters_with(module, source)?,
                None => Script::compile_with(source, modules)?.parameters().to_vec(),
            };
            let parameter = parameters.iter().find(|parameter| parameter.name == *name);
            let unknown = || ScriptError::UnknownParameter(name.clone());
            parameter.ok_or_else(unknown)?.ty
        }
    };
    let equals = match declared.value {
        Value::Missing => " = ",
        Value::Number(_) | Value::Formula(_) => "",
    };
    let place = declared.value_at.clone();
    let parameter = declared.parameter(ty);
    parameter.check(value)?;
    check(&parameter, value)?;
    let mut written = source.to_string();
    written.replace_range(place, &format!("{equals}{}", ty.literal(ty.bits(value))));
    Ok(written)
}

/// Whether `text` is a single word that can name something, and not one that the language keeps for
/// itself.
pub(crate) fn is_name(text: &str) -> bool {
    matches!(&tokens(text)[..], [(_, Token::Ident(name), _)] if name == text)
}

/// Where the last of `words` is in `source`, which has them in this order, maybe with others in
/// between. Comments do not count.
pub(crate) fn place_of(source: &str, words: &[&str]) -> Option<usize> {
    let mut tokens = tokens(source).into_iter();
    let mut place = None;
    for word in words {
        place = Some(
            tokens
                .find(|(start, _, end)| source[*start..*end] == **word)?
                .0,
        );
    }
    place
}

/// The formula of each parameter in `source` that has one.
pub(crate) fn formulas(source: &str) -> impl Iterator<Item = (String, String)> {
    let parameters = declared(source).into_iter();
    parameters.filter_map(|declared| match declared.value {
        Value::Formula(formula) => Some((declared.said.name, formula)),
        Value::Missing | Value::Number(_) => None,
    })
}

/// Which values differ between two versions of a script, with the numbers in `new`. This is `None`
/// if anything else differs too. The history uses it to describe an edit, such as
/// "Set height on flat base to 0.5".
pub fn changed_values(old: &str, new: &str) -> Option<Vec<(String, f64)>> {
    let (old, before) = without_numbers(old);
    let (new, after) = without_numbers(new);
    if old != new {
        return None;
    }
    let changed = before
        .into_iter()
        .zip(after)
        .filter(|(old, new)| old != new);
    changed
        .map(|(_, (name, value))| Some((name, value?)))
        .collect()
}

/// A hash of `source` without its parameters' numbers. It changes with anything else in the
/// script.
pub(crate) fn wording(source: &str, modules: &Modules) -> u64 {
    let mut hasher = DefaultHasher::new();
    without_numbers(source).0.hash(&mut hasher);
    for (name, source) in modules.written() {
        (name, without_numbers(source).0).hash(&mut hasher);
    }
    hasher.finish()
}

/// Removes the values from `source`. Each parameter that has a number, or no value, then ends
/// after its type. Returns the result and those values, in order.
fn without_numbers(source: &str) -> (String, Vec<(String, Option<f64>)>) {
    let mut rest = source.to_string();
    let mut numbers = Vec::new();
    // Edit from the last to the first, so that the positions of the earlier ones stay valid.
    for declared in declared(source).into_iter().rev() {
        let number = match declared.value {
            Value::Number(number) => Some(number.value),
            Value::Missing => None,
            Value::Formula(_) => continue,
        };
        rest.replace_range(declared.head_end..declared.value_at.end, "");
        numbers.push((declared.said.name, number));
    }
    numbers.reverse();
    (rest, numbers)
}

/// The text of a script or a module, as far as the compiler can tell it from others. For each
/// parameter that the script loads as it runs, only the kind of number is kept. Scripts whose texts
/// have the same forms compile to the same result, whatever those numbers are, as long as the
/// parameters can take them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Form {
    /// The name of the module, if it is one.
    module: Option<String>,
    text: String,
}

/// The [`Form`] of a script and of the modules that it uses, with the numbers in them that it loads
/// as it runs. `parameters` are all that it has, and `loaded` those that it loads.
pub(crate) fn forms(
    source: &str,
    modules: &Modules,
    parameters: &[Parameter],
    loaded: &[Parameter],
) -> (Vec<Form>, Vec<(String, f64)>) {
    let mut numbers = Vec::new();
    let has = |among: &[Parameter], name: &str| among.iter().any(|p| p.name == name);
    let modules = modules.written().map(|(name, text)| (Some(name), text));
    let texts = std::iter::once((None, source)).chain(modules);
    let forms = texts.map(|(module, source)| {
        let mut text = source.to_string();
        for declared in declared(source).into_iter().rev() {
            let Value::Number(Number { value, ty }) = declared.value else {
                continue;
            };
            let name = declared.said.name;
            let name = module.map_or(name.clone(), |module| full_name(module, &name));
            if has(loaded, &name) {
                text.replace_range(declared.value_at, &format!("{ty:?}"));
                numbers.push((name, value));
            } else if !has(parameters, &name) {
                // The script does not use this one of a module, so its number does not matter.
                text.replace_range(declared.value_at, "");
            }
        }
        Form {
            module: module.map(str::to_string),
            text,
        }
    });
    (forms.collect(), numbers)
}

#[cfg(test)]
mod tests {
    use distill_core::LengthUnit;

    use super::*;

    const SDF: &str = "\nfn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }\n";

    fn set(parameters: &str, name: &str, value: f64) -> Result<String, SetValueError> {
        let set = set_value(
            &format!("{parameters}{SDF}"),
            &Modules::default(),
            None,
            name,
            value,
        )?;
        Script::compile(&set).unwrap_or_else(|e| panic!("{set}: {e}"));
        Ok(set.strip_suffix(SDF).expect("the rest is as it was").into())
    }

    /// The text does not say what an alias stands for.
    #[test]
    fn a_type_can_come_from_a_module() {
        let modules = Modules::compile(&[("types".into(), "alias Count = u32;".into())].into());
        let from =
            |package: &str| format!("import {package}::types::Count;\noverride teeth: Count = 12;");
        for (module, source) in [
            (Some("gear"), from("object")),
            (Some("gear"), from("super")),
            (Some("gear"), from("package")),
            (None, format!("{}{SDF}", from("object"))),
        ] {
            let set = |value| set_value(&source, &modules, module, "teeth", value);
            assert_eq!(set(14.0).unwrap(), source.replace("12", "14u"));
            assert!(set(0.5).is_err());
        }
    }

    #[test]
    fn only_the_number_changes() {
        for (before, value, after) in [
            ("override a: f32 = 0.5;", 0.25, "override a: f32 = 0.25;"),
            ("override a: f32 = -0.5;", 3.0, "override a: f32 = 3.0;"),
            ("override a: f32 = 1;", -2.5, "override a: f32 = -2.5;"),
            (
                "override a: f32 = 1.0;",
                0.1f32.into(),
                "override a: f32 = 0.1;",
            ),
            ("override a: f32 = 1.0;", 1e-7, "override a: f32 = 1e-7;"),
            ("override a: f32 = 1.0;", -0.0, "override a: f32 = 0.0;"),
            ("override a: i32 = 4;", -7.0, "override a: i32 = -7;"),
            ("override a: u32 = 1u;", 2.0, "override a: u32 = 2u;"),
            ("override a = 1u;", 2.0, "override a = 2u;"),
            ("override a = 1.0;", 2.0, "override a = 2.0;"),
            ("override a: bool = true;", 0.0, "override a: bool = false;"),
            ("override a: f32;", 2.0, "override a: f32 = 2.0;"),
            ("override a = 1;", 2.0, "override a = 2;"),
            (
                "override a: f32 = /* mm; = */ 0.5 /* 2 */;",
                0.25,
                "override a: f32 = /* mm; = */ 0.25 /* 2 */;",
            ),
            (
                "override a: f32 = // How.\n 0.5;",
                0.25,
                "override a: f32 = // How.\n 0.25;",
            ),
            (
                "override a: f32 // How.\n;",
                0.25,
                "override a: f32 = 0.25 // How.\n;",
            ),
            (
                "alias Real = f32; override a: Real = 1.0;",
                2.0,
                "alias Real = f32; override a: Real = 2.0;",
            ),
            (
                "// How é.\n@choices(One, Two) override a: u32 = 0; // a = 0\noverride b: f32 = 1.0;",
                1.0,
                "// How é.\n@choices(One, Two) override a: u32 = 1u; // a = 0\noverride b: f32 = 1.0;",
            ),
        ] {
            assert_eq!(set(before, "a", value).as_deref(), Ok(after));
        }
    }

    #[test]
    fn a_new_unit_converts_the_value_and_its_limits_and_nothing_else() {
        let millimetres = ValueUnit(Some(LengthUnit::Millimetres));
        let two_centimetres = ModelUnit::new(2.0, LengthUnit::Centimetres).ok();
        for (before, model_unit, after) in [
            (
                "// é\n@unit(model) @min(0.0) // Low.\n@max(1.5)\noverride a: f32 = 0.5; override b: f32 = ;",
                two_centimetres,
                "// é\n@unit(mm) @min(0.0) // Low.\n@max(30.0)\noverride a: f32 = 10.0; override b: f32 = ;",
            ),
            // A limit that depends on the model stays, and so does a value past its limits.
            (
                "@unit(model) @min(0.1 * size) @max(1.0) override a = 2.0;",
                two_centimetres,
                "@unit(mm) @min(0.1 * size) @max(20.0) override a = 40.0;",
            ),
            (
                "@unit(cm) override a: f32;",
                None,
                "@unit(mm) override a: f32;",
            ),
            // Without a size, a model unit is a millimetre, so the number is not rounded either.
            (
                "@unit(model) override a: f32 = 123.45678;",
                None,
                "@unit(mm) override a: f32 = 123.45678;",
            ),
        ] {
            assert_eq!(
                set_unit(before, "a", millimetres, model_unit).unwrap(),
                after
            );
        }
        let error = set_unit("override a: f32 = 0.5;", "a", millimetres, None).unwrap_err();
        assert_eq!(error, SetValueError::NoUnit("a".into()));
    }

    #[test]
    fn a_value_the_parameter_does_not_take_is_refused() {
        let refused = |parameters: &str, name: &str, value| {
            set(parameters, name, value).unwrap_err().to_string()
        };
        assert!(refused("override a: u32 = 1;", "a", 1.5).contains("u32"));
        assert!(refused("override a: f32 = 1.0;", "b", 1.0).contains("named `b`"));
        let choices = "@choices(One, Two) override a: u32 = 0;";
        assert!(refused(choices, "a", 2.0).contains("0 (One) or 1 (Two)"));
        assert!(refused("override a = 1;", "a", 1.5).contains("i32"));
        assert!(set("override a: f32 = ;", "a", 1.0).is_err());
    }

    /// A script that is being edited often does not parse.
    #[test]
    fn a_script_that_does_not_parse_still_has_its_values() {
        let source = "alias Real = Length; alias Length = f32; alias Round = Round;
            override x: Real = 0.5; override y: Round = 1.0;
            override b: f32 = ;\n// How.\n@choices(One, Two)\noverride a: u32 = 0u;
            override c: f32 = 1.0\nfn sdf(p: vec3<f32>, d: f32) -> f32 { return d + $; }
            override e: f32 = a * 2.0;";
        assert!(Script::compile(source).is_err());
        let parameters = read_parameters(source, &[]);
        let [x, a, e] = &parameters[..] else {
            panic!("{parameters:?}");
        };
        assert_eq!((a.name.as_str(), a.default), ("a", Some(0.0)));
        assert_eq!((x.name.as_str(), x.ty), ("x", ParameterType::F32));
        assert!(
            set_value(source, &Modules::default(), None, "x", 0.25)
                .unwrap()
                .contains("x: Real = 0.25;")
        );
        assert_eq!(a.about.as_deref(), Some("How."));
        assert_eq!(a.choices, ["One", "Two"]);
        assert_eq!(e.formula.as_deref(), Some("a * 2.0"));
        assert_eq!(
            set_value(source, &Modules::default(), None, "a", 1.0).unwrap(),
            source.replace("0u", "1u")
        );
    }

    /// This module must find the same parameters that the compiler does.
    #[test]
    fn parameters_read_are_those_compiled() {
        let source = format!(
            "alias Real = f32; // How.\noverride a: Real = 0.1; override b = 2; override c = 3u;
            override e: bool = true; override f: f32; override g = -0.5;
            // A choice.\n@choices(One, Two) override h: i32 = 1; override i: f32 = f * 2.0;{SDF}"
        );
        let script = Script::compile(&source).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            read_parameters(&source, script.parameters()),
            script.parameters()
        );
    }

    /// This also covers a parameter that others are worked out from, although the script then
    /// has to be compiled again.
    #[test]
    fn a_scripts_wording_is_the_same_whatever_its_values() {
        let source = format!("override a: f32 = 1.0; override b: f32 = a * 0.8;{SDF}");
        let compile = |source: &str| Script::compile(source).unwrap_or_else(|e| panic!("{e}"));
        let script = compile(&source);
        let valued = source.replace("1.0", "2.0");
        assert!(
            script
                .with_numbers_of(&valued, &Modules::default())
                .is_none()
        );
        assert_eq!(compile(&valued).wording(), script.wording());
        let reworded = source.replace("0.8", "0.9");
        assert_ne!(compile(&reworded).wording(), script.wording());
    }

    #[test]
    fn a_formula_is_only_changed_when_that_is_asked() {
        let source = format!("override a: f32 = 1.0; override b: f32 = a * 2.0;{SDF}");
        let error = set_value(&source, &Modules::default(), None, "b", 3.0).unwrap_err();
        assert!(error.to_string().contains("`a * 2.0`"), "{error}");
        assert_eq!(
            replace_value(&source, "b", 3.0).unwrap(),
            source.replace("a * 2.0", "3.0")
        );
    }

    #[test]
    fn scripts_that_differ_in_numbers_alone_are_told() {
        let script = |a: &str, b: &str| format!("override a: f32{a};\noverride b: f32 = {b};{SDF}");
        let first = script(" = 1.0", "2.0");
        let changed = |new: &str| changed_values(&first, new);
        assert_eq!(changed(&first), Some(vec![]));
        assert_eq!(
            changed(&script(" = 1.5", "2.0")),
            Some(vec![("a".into(), 1.5)])
        );
        assert_eq!(changed(&script(" = 1.0", "a")), None);
        assert_eq!(changed(&first.replace("return d", "return -d")), None);
        assert_eq!(changed("override"), None);
        let broken = |a: &str| script(a, "2.0").replace("return d", "return +");
        assert_eq!(
            changed_values(&broken(" = 1.0"), &broken(" = 3.0")),
            Some(vec![("a".into(), 3.0)])
        );
        assert_eq!(
            changed_values(&script("", "2.0"), &first),
            Some(vec![("a".into(), 1.0)])
        );
    }
}
