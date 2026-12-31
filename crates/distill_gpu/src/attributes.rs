//! Reads what a script says about its parameters besides their types and values: the comments above
//! them, and distill's own attributes. The app uses this to show a good control for each parameter.
//!
//! - `@choices(Union, Subtraction)` names what the values 0, 1 and so on stand for.
//! - `@min(0.0)`, `@max(0.5 * size)` and `@nudge(0.05)` guide whoever sets the value: its smallest
//!   and largest value, and how much it changes by as it is dragged. The script itself can have any
//!   value.
//! - `@unit(mm)` says that the value is a length in millimetres. It can also be `cm`, `m`, `in` or
//!   `model`, for model units. The script gets the value in model units, whatever its unit is.
//! - `@starts_at(bottom + 0.02 * height)` gives the value to start with, worked out from the size
//!   of the model when the script is added as a step.
//! - `@unit(real)` is for a length that should not grow with the model, such as a wall. When the
//!   script is added as a step, this becomes the unit of the model's size, or model units if it has
//!   none.
//!
//! [`start_at`] does what has to happen when a script is added. Until then, a limit that depends on
//! the model has no effect.
//!
//! WGSL does not know these attributes, so they are replaced with spaces before a script is
//! compiled. Everything else stays where it was, so that errors still point at the right place. Any
//! other attribute that WGSL does not know is refused.

use distill_core::ModelUnit;
use wesl::syntax::{
    Attribute, BinaryOperator, Declaration, DeclarationKind, Expression, ExpressionNode,
    GlobalDeclaration, LiteralExpression, TranslationUnit, UnaryOperator,
};

use crate::{Limits, Parameter, ParameterType, ScriptError, ValueUnit, shaders::SourceLocation};

const CHOICES: &str = "choices";
const STARTS_AT: &str = "starts_at";
const MIN: &str = "min";
const MAX: &str = "max";
const NUDGE: &str = "nudge";
const UNIT: &str = "unit";
/// The unit that [`start_at`] replaces with that of the model's size.
const REAL: &str = "real";

/// Where a model is and how large it is, in model units. Formulas such as `@starts_at(bottom)` can
/// use these by name.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Places {
    /// The y of the lowest point.
    pub bottom: f64,
    /// The y of the highest point.
    pub top: f64,
    /// The middle of the box around the model.
    pub centre: [f64; 3],
    /// The height, from bottom to top.
    pub height: f64,
    /// The model's width: the longer of its two horizontal sides, along x or z.
    pub width: f64,
    /// The model's longest side.
    pub size: f64,
    /// How long a model unit is, if the model has a size.
    pub model_unit: Option<ModelUnit>,
}

impl Places {
    /// The unit of the model's size, or model units if it has none.
    fn own_unit(&self) -> ValueUnit {
        ValueUnit(self.model_unit.map(ModelUnit::unit))
    }

    /// The same places and sizes in `unit`.
    fn in_unit(&self, unit: ValueUnit) -> Self {
        let factor = ValueUnit::MODEL.in_other(unit, self.model_unit);
        Self {
            bottom: self.bottom * factor,
            top: self.top * factor,
            centre: self.centre.map(|along| along * factor),
            height: self.height * factor,
            width: self.width * factor,
            size: self.size * factor,
            model_unit: self.model_unit,
        }
    }

    /// The value of the place or size that scripts call `name`.
    fn named(&self, name: &str) -> Option<f64> {
        Some(match name {
            "bottom" => self.bottom,
            "top" => self.top,
            "centre_x" => self.centre[0],
            "centre_y" => self.centre[1],
            "centre_z" => self.centre[2],
            "height" => self.height,
            "width" => self.width,
            "size" => self.size,
            _ => return None,
        })
    }

    /// The value of the size that scripts call `name`, or `None` if it is a place. A formula
    /// that uses only sizes gives a length.
    fn length_named(&self, name: &str) -> Option<f64> {
        match name {
            "height" | "width" | "size" => self.named(name),
            _ => None,
        }
    }

    /// Rounds `value` to about a thousandth of the model's size. A length always keeps two
    /// digits, however small it is compared to the model, so that a length measured across a
    /// thin model never becomes 0.
    fn rounded(&self, value: f64, is_length: bool) -> f64 {
        let of_size = 3.0 - self.size.log10().floor();
        let of_value = 1.0 - value.abs().log10().floor();
        let decimals = match is_length {
            true => of_size.max(of_value),
            false => of_size,
        };
        let decimals = decimals.clamp(0.0, 12.0) as usize;
        let rounded: f64 = format!("{value:.decimals$}")
            .parse()
            .expect("it was written as a number");
        // Adding zero turns -0 into 0.
        rounded + 0.0
    }
}

/// What a script says about one of its parameters.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Said {
    pub(crate) name: String,
    pub(crate) about: Option<String>,
    pub(crate) choices: Vec<String>,
    pub(crate) limits: Limits,
    /// The value's unit, if it is a length with one.
    pub(crate) unit: Option<ValueUnit>,
}

impl Said {
    /// Reads what `declaration` says about its parameter. `start` is where it starts in the text
    /// that was parsed, which begins at `parsed_from` in `source`.
    pub(crate) fn of(
        source: &str,
        start: usize,
        parsed_from: usize,
        declaration: &Declaration,
    ) -> Result<Self, ScriptError> {
        let mut said = Self {
            name: declaration.ident.to_string(),
            about: comment_above(source, start),
            choices: Vec::new(),
            limits: Limits::default(),
            unit: None,
        };
        for attribute in &declaration.attributes {
            let Attribute::Custom(custom) = attribute.node() else {
                continue;
            };
            let arguments = custom.arguments.as_deref().unwrap_or_default();
            let at = parsed_from + attribute.span().start;
            match custom.name.as_str() {
                CHOICES => said.choices = choices(source, at, arguments)?,
                UNIT => {
                    // Without a model there is no real unit yet.
                    let named = unit_of(source, at, arguments)?;
                    said.unit = Some(named.unwrap_or(ValueUnit::MODEL));
                }
                STARTS_AT => {
                    // Work it out for an arbitrary model, to check that it can be worked out at
                    // all.
                    formula(source, at, STARTS_AT, arguments, &Places::default())?;
                }
                name @ (MIN | MAX | NUDGE) => {
                    formula(source, at, name, arguments, &Places::default())?;
                    let value = number(arguments);
                    match name {
                        MIN => said.limits.min = value,
                        MAX => said.limits.max = value,
                        _ => said.limits.nudge = value,
                    }
                    said.limits
                        .check()
                        .map_err(|message| wrong(source, at, message.to_string()))?;
                }
                // The compiler would refuse this too, but would not say where it is.
                name => {
                    let message = format!(
                        "a parameter has no `@{name}`; it may have `@{CHOICES}`, `@{STARTS_AT}`, \
                         `@{MIN}`, `@{MAX}`, `@{NUDGE}` or `@{UNIT}`"
                    );
                    return Err(wrong(source, at, message));
                }
            }
        }
        Ok(said)
    }
}

/// Returns `source` without distill's own attributes, and what they say about its parameters. A
/// source that does not parse is returned unchanged, so that the compiler can say what is wrong.
pub(crate) fn take(source: &str) -> Result<(String, Vec<Said>), ScriptError> {
    let Ok(unit) = source.parse::<TranslationUnit>() else {
        return Ok((source.to_string(), Vec::new()));
    };
    let mut plain = source.to_string();
    let mut said = Vec::new();
    for (start, declaration) in overrides(&unit) {
        said.push(Said::of(source, start, 0, declaration)?);
        for attribute in &declaration.attributes {
            if !matches!(attribute.node(), Attribute::Custom(_)) {
                continue;
            }
            let place = attribute.span().range();
            let blank = source[place.clone()].chars().map(|c| match c {
                '\n' => "\n".to_string(),
                c => " ".repeat(c.len_utf8()),
            });
            let blank: String = blank.collect();
            plain.replace_range(place, &blank);
        }
    }
    Ok((plain, said))
}

/// Adds what was `said` about the parameters to `parameters`. Choices that do not suit their
/// parameter are refused.
pub(crate) fn describe(parameters: &mut [Parameter], said: Vec<Said>) -> Result<(), ScriptError> {
    for Said {
        name,
        about,
        choices,
        limits,
        unit,
    } in said
    {
        let Some(parameter) = parameters.iter_mut().find(|p| p.name == name) else {
            continue;
        };
        parameter.about = about;
        if !limits.suit(parameter.ty) {
            let ty = parameter.ty;
            return Err(ScriptError::LimitsOf { name, ty });
        }
        parameter.limits = limits;
        if unit.is_some() && parameter.ty != ParameterType::F32 {
            let ty = parameter.ty;
            return Err(ScriptError::UnitOf { name, ty });
        }
        parameter.unit = unit;
        if choices.is_empty() {
            continue;
        }
        if !matches!(parameter.ty, ParameterType::U32 | ParameterType::I32) {
            return Err(ScriptError::ChoicesOf {
                name,
                ty: parameter.ty,
            });
        }
        parameter.choices = choices;
        if let Some(default) = parameter.default {
            parameter.check(default)?;
        }
    }
    Ok(())
}

/// Fits a ready-made script to a model, before it is added as a step. This is why a hole added to a
/// large model is larger than one added to a small model.
///
/// `source` is a script that compiles. Each parameter with a `@starts_at` formula gets the value
/// that the formula works out to. Limits with a formula become numbers, and `@unit(real)` becomes
/// the unit of the model's size. Returns the changed script.
pub fn start_at(source: &str, places: &Places) -> Result<String, ScriptError> {
    let Ok(unit) = source.parse::<TranslationUnit>() else {
        return Ok(source.to_string());
    };
    let mut edits = Vec::new();
    for (_, declaration) in overrides(&unit) {
        let custom = |name| {
            let mut attributes = declaration.attributes.iter();
            attributes.find_map(|attribute| match attribute.node() {
                Attribute::Custom(custom) if custom.name == name => {
                    let arguments = custom.arguments.as_deref().unwrap_or_default();
                    Some((attribute.span().range(), arguments))
                }
                _ => None,
            })
        };
        let mut value_unit = ValueUnit::MODEL;
        if let Some((place, arguments)) = custom(UNIT) {
            value_unit = unit_of(source, place.start, arguments)?.unwrap_or(places.own_unit());
            edits.push((place, format!("@{UNIT}({})", value_unit.name())));
        }
        let places = &places.in_unit(value_unit);
        for attribute in &declaration.attributes {
            let Attribute::Custom(custom) = attribute.node() else {
                continue;
            };
            let place = attribute.span().range();
            let arguments = custom.arguments.as_deref().unwrap_or_default();
            let come_to = |name| {
                let value = formula(source, place.start, name, arguments, places)?;
                let length = |name: &str| places.length_named(name);
                let is_length = come_to_number(arguments, &length).is_some();
                Ok::<_, ScriptError>(format!("{:?}", places.rounded(value, is_length)))
            };
            match (custom.name.as_str(), &declaration.initializer) {
                (STARTS_AT, Some(default)) => {
                    edits.push((default.span().range(), come_to(STARTS_AT)?));
                    // Include the rest of the line.
                    let after = &source[place.end..];
                    let space = after.len() - after.trim_start().len();
                    edits.push((place.start..place.end + space, String::new()));
                }
                (name @ (MIN | MAX | NUDGE), _) if number(arguments).is_none() => {
                    edits.push((place.clone(), format!("@{name}({})", come_to(name)?)));
                }
                _ => {}
            }
        }
    }
    // Edit from the last to the first, so that the positions of the earlier ones stay valid.
    edits.sort_by_key(|(place, _)| std::cmp::Reverse(place.start));
    let mut started = source.to_string();
    for (place, text) in edits {
        started.replace_range(place, &text);
    }
    Ok(started)
}

/// Changes the `@unit` of the parameter that `source`, a single declaration, declares, and
/// passes its limits through `convert`. A limit that depends on the model has no value yet, so it
/// stays as it is.
pub(crate) fn with_unit(source: &str, to: ValueUnit, convert: impl Fn(f64) -> f64) -> String {
    let Ok(unit) = source.parse::<TranslationUnit>() else {
        return source.to_string();
    };
    let declaration = overrides(&unit).next().map(|(_, declaration)| declaration);
    let mut edits = Vec::new();
    for attribute in declaration.iter().flat_map(|found| &found.attributes) {
        let Attribute::Custom(custom) = attribute.node() else {
            continue;
        };
        let text = match custom.name.as_str() {
            UNIT => to.name().to_string(),
            MIN | MAX | NUDGE => {
                let limit = custom.arguments.as_deref().and_then(number);
                let Some(limit) = limit else { continue };
                format!("{:?}", convert(limit))
            }
            _ => continue,
        };
        let place = attribute.span().range();
        edits.push((place, format!("@{}({text})", custom.name)));
    }
    // Edit from the last to the first, so that the positions of the earlier ones stay valid.
    edits.sort_by_key(|(place, _)| std::cmp::Reverse(place.start));
    let mut changed = source.to_string();
    for (place, text) in edits {
        changed.replace_range(place, &text);
    }
    changed
}

/// The parameters that `unit` declares, each with the position where its declaration starts.
pub(crate) fn overrides(unit: &TranslationUnit) -> impl Iterator<Item = (usize, &Declaration)> {
    unit.global_declarations
        .iter()
        .filter_map(|node| match node.node() {
            GlobalDeclaration::Declaration(declaration)
                if declaration.kind == DeclarationKind::Override =>
            {
                let attributes = declaration.attributes.iter();
                let first = attributes.map(|attribute| attribute.span().start).min();
                let start = node.span().start;
                Some((first.map_or(start, |first| first.min(start)), declaration))
            }
            _ => None,
        })
}

/// The comment directly above `offset` in `source`, as a single line.
fn comment_above(source: &str, offset: usize) -> Option<String> {
    let line_start = source[..offset].rfind('\n').map_or(0, |end| end + 1);
    let mut lines: Vec<&str> = source[..line_start]
        .lines()
        .rev()
        .map_while(|line| line.trim().strip_prefix("//"))
        .map(|line| line.trim_start_matches('/').trim())
        .collect();
    lines.reverse();
    (!lines.is_empty()).then(|| lines.join(" "))
}

/// The names that the `@choices` attribute at `at` gives.
fn choices(
    source: &str,
    at: usize,
    arguments: &[ExpressionNode],
) -> Result<Vec<String>, ScriptError> {
    let names: Option<Vec<String>> = arguments.iter().map(word).collect();
    names.filter(|names| !names.is_empty()).ok_or_else(|| {
        let message = "`@choices` takes what the values 0, 1 and on are called, as in \
                       `@choices(Union, Subtraction)`";
        wrong(source, at, message.to_string())
    })
}

/// The unit that the `@unit` attribute at `at` gives, or `None` for `real`.
fn unit_of(
    source: &str,
    at: usize,
    arguments: &[ExpressionNode],
) -> Result<Option<ValueUnit>, ScriptError> {
    let name = match arguments {
        [name] => word(name),
        _ => None,
    };
    match name.as_deref() {
        Some(REAL) => Ok(None),
        name => name.and_then(ValueUnit::named).map(Some).ok_or_else(|| {
            let message = "`@unit` takes one of `mm`, `cm`, `m`, `in`, `model` and `real`";
            wrong(source, at, message.to_string())
        }),
    }
}

/// The value of the attribute `name` at `at`, for a model that reaches as far as `places`.
fn formula(
    source: &str,
    at: usize,
    name: &str,
    arguments: &[ExpressionNode],
    places: &Places,
) -> Result<f64, ScriptError> {
    come_to_number(arguments, &|name| places.named(name)).ok_or_else(|| {
        let message = format!(
            "`@{name}` takes a sum of numbers and `bottom`, `top`, `centre_x`, `centre_y`, \
             `centre_z`, `height`, `width` and `size`, as in `@{name}(bottom + 0.02 * height)`"
        );
        wrong(source, at, message)
    })
}

/// The value of an attribute's `arguments`, if it is the same for every model.
fn number(arguments: &[ExpressionNode]) -> Option<f64> {
    come_to_number(arguments, &|_| None)
}

/// The value of an attribute's only argument. `named` gives the value of each word in it.
fn come_to_number(
    arguments: &[ExpressionNode],
    named: &dyn Fn(&str) -> Option<f64>,
) -> Option<f64> {
    match arguments {
        [value] => worked_out(value, named),
        _ => None,
    }
}

/// The value of `expression`. `named` gives the value of each word in it.
fn worked_out(expression: &ExpressionNode, named: &dyn Fn(&str) -> Option<f64>) -> Option<f64> {
    Some(match expression.node() {
        Expression::Literal(LiteralExpression::AbstractInt(value)) => *value as f64,
        Expression::Literal(LiteralExpression::AbstractFloat(value)) => *value,
        Expression::Parenthesized(inner) => worked_out(&inner.expression, named)?,
        Expression::Unary(unary) if unary.operator == UnaryOperator::Negation => {
            -worked_out(&unary.operand, named)?
        }
        Expression::Binary(binary) => {
            let left = worked_out(&binary.left, named)?;
            let right = worked_out(&binary.right, named)?;
            match binary.operator {
                BinaryOperator::Addition => left + right,
                BinaryOperator::Subtraction => left - right,
                BinaryOperator::Multiplication => left * right,
                _ => return None,
            }
        }
        _ => named(&word(expression)?)?,
    })
}

/// `expression` as a word, if it is a single word.
fn word(expression: &ExpressionNode) -> Option<String> {
    match expression.node() {
        Expression::TypeOrIdentifier(name)
            if name.path.is_none() && name.template_args.is_none() =>
        {
            Some(name.ident.to_string())
        }
        _ => None,
    }
}

fn wrong(source: &str, at: usize, message: String) -> ScriptError {
    ScriptError::Attribute {
        message,
        location: SourceLocation::of_offset(source, at),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Script;

    const SDF: &str = "\nfn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }";

    fn compile(parameters: &str) -> Result<Script, ScriptError> {
        Script::compile(&format!("{parameters}{SDF}"))
    }

    #[test]
    fn a_parameter_has_its_choices_and_what_is_said_of_it() {
        let script = compile(
            "// A script.\n\n// What it does\n// with the model.\n@choices(Union, Subtraction)\n\
             override operation: u32 = 1u;\noverride size: f32 = 1.0;",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let [operation, size] = script.parameters() else {
            panic!("{:?}", script.parameters());
        };
        assert_eq!(operation.choices, ["Union", "Subtraction"]);
        assert_eq!(
            operation.about.as_deref(),
            Some("What it does with the model.")
        );
        assert_eq!(operation.default, Some(1.0));
        assert_eq!((&size.about, size.choices.len()), (&None, 0));
        assert!(script.values(&[("operation", 0.0)]).is_ok());
        let error = script
            .values(&[("operation", 2.0)])
            .unwrap_err()
            .to_string();
        assert!(error.contains("0 (Union) or 1 (Subtraction)"), "{error}");
    }

    /// Each mistake is reported on its own line, or with the name of the parameter it is about.
    #[test]
    fn a_mistake_in_an_attribute_is_told_of() {
        for (parameter, says) in [
            (
                "@choices(Union, 2)\noverride a: u32 = 0u;",
                "2:1: `@choices` takes",
            ),
            ("@choices()\noverride a: u32 = 0u;", "2:1: `@choices` takes"),
            (
                "@choices(Union, Subtraction)\noverride a: f32 = 0.0;",
                "`a` is f32",
            ),
            (
                "@choices(Union, Subtraction)\noverride a: u32 = 2u;",
                "0 (Union) or 1 (Subtraction)",
            ),
            (
                "@starts_at(botom)\noverride a: f32 = 0.0;",
                "2:1: `@starts_at` takes",
            ),
            (
                "@starts_at(size / 2)\noverride a: f32 = 0.0;",
                "2:1: `@starts_at` takes",
            ),
            (
                "@choice(Union, Subtraction)\noverride a: u32 = 0u;",
                "2:1: a parameter has no `@choice`",
            ),
        ] {
            let error = compile(&format!("// A script.\n{parameter}")).unwrap_err();
            assert!(error.to_string().contains(says), "{parameter}: {error}");
        }
    }

    /// The attributes do not change the position of any other error.
    #[test]
    fn an_error_after_an_attribute_keeps_its_place() {
        let script = "@starts_at(top) override a: f32 = nope;\n";
        let error = compile(script).unwrap_err();
        let place = error.location().unwrap();
        assert_eq!((place.line, place.column), (1, 35), "{error}");
    }

    /// A limit that depends on the model has no effect until the script is added to one.
    #[test]
    fn limits_are_told_once_they_are_numbers() {
        let script = "// How.\n@min(0.0) @max(0.5 * size)\n@nudge(0.05)\n@starts_at(0.1 * size)\n\
                      override a: f32 = 1.0;";
        let limits = compile(script).unwrap().parameters()[0].limits;
        let known = Limits {
            min: Some(0.0),
            max: None,
            nudge: Some(0.05),
        };
        assert_eq!(limits, known);
        let places = Places {
            size: 10.4,
            ..Places::default()
        };
        let started = start_at(&format!("{script}{SDF}"), &places).unwrap();
        let expected = "// How.\n@min(0.0) @max(5.2)\n@nudge(0.05)\noverride a: f32 = 1.04;";
        assert_eq!(started, format!("{expected}{SDF}"));
        let limits = Script::compile(&started).unwrap().parameters()[0].limits;
        assert_eq!(limits.max, Some(5.2));
    }

    #[test]
    fn limits_that_cannot_be_are_refused() {
        for (script, message) in [
            (
                "@min(2.0) @max(1.0) override a: f32 = 1.0;",
                "more than `@max`",
            ),
            ("@nudge(0.0) override a: f32 = 1.0;", "more than 0"),
            ("@max() override a: f32 = 1.0;", "`@max` takes"),
            ("@min(0.0) override a: bool = true;", "is bool"),
            ("@min(1.4) override a: u32 = 3u;", "is u32"),
            ("@max(-1) override a: u32 = 3u;", "is u32"),
            ("@nudge(0.5) override a: i32 = 3;", "is i32"),
        ] {
            let error = compile(script).unwrap_err().to_string();
            assert!(error.contains(message), "{script}: {error}");
        }
    }

    /// Only a length with `@unit(real)` starts in the unit of the model's size.
    #[test]
    fn a_real_length_starts_in_the_unit_of_the_models_size() {
        let script = format!(
            "@unit(real) @starts_at(0.02 * size) @max(0.5 * size)\noverride wall: f32 = 1.0;\n\
             @unit(model) @starts_at(size)\noverride depth: f32 = 1.0;{SDF}"
        );
        let started = |model_unit| {
            let places = Places {
                size: 10.0,
                model_unit,
                ..Places::default()
            };
            let started = start_at(&script, &places).unwrap();
            started.strip_suffix(SDF).unwrap().to_string()
        };
        assert_eq!(
            started(None),
            "@unit(model) @max(5.0)\noverride wall: f32 = 0.2;\n\
             @unit(model) override depth: f32 = 10.0;"
        );
        let centimetres = ModelUnit::new(0.9, distill_core::LengthUnit::Centimetres).ok();
        assert_eq!(
            started(centimetres),
            "@unit(cm) @max(4.5)\noverride wall: f32 = 0.18;\n\
             @unit(model) override depth: f32 = 10.0;"
        );
    }

    #[test]
    fn a_unit_that_cannot_be_is_refused() {
        for (script, message) in [
            ("@unit(km) override a: f32 = 1.0;", "`@unit` takes"),
            ("@unit() override a: f32 = 1.0;", "`@unit` takes"),
            ("@unit(mm) override a: u32 = 1u;", "is u32"),
            (
                "override a: f32 = 1.0; @unit(mm) override b: f32 = a * 2.0;",
                "is worked out",
            ),
        ] {
            let error = compile(script).unwrap_err().to_string();
            assert!(error.contains(message), "{script}: {error}");
        }
    }

    /// If the rounding depended only on the longest side, this length would become 0.
    #[test]
    fn a_length_across_a_thin_model_is_never_rounded_to_nothing() {
        let script = format!(
            "@starts_at(0.5 * height) @min(0.01 * height) @nudge(0.001 * height)\n\
             override a: f32 = 1.0;{SDF}"
        );
        let places = Places {
            height: 0.4,
            size: 2000.0,
            ..Places::default()
        };
        let started = start_at(&script, &places).unwrap();
        let started = Script::compile(&started).unwrap();
        let parameter = &started.parameters()[0];
        assert_eq!(parameter.default, Some(0.2));
        assert_eq!(parameter.limits.min, Some(0.004));
        assert_eq!(parameter.limits.nudge, Some(0.0004));
    }

    /// A script belongs to its writer, who can put any value in it.
    #[test]
    fn a_script_may_hold_a_value_past_its_limits() {
        let script = format!("@min(0.0) @max(1.0) override a: f32 = 5.0;{SDF}");
        let compiled = Script::compile(&script).unwrap();
        assert_eq!(compiled.parameters()[0].default, Some(5.0));
        let error = crate::set_value(&script, &crate::Modules::default(), None, "a", 2.0)
            .unwrap_err()
            .to_string();
        assert!(error.contains("from 0 to 1"), "{error}");
        let set = crate::set_value(&script, &crate::Modules::default(), None, "a", 1.0).unwrap();
        assert!(set.contains("a: f32 = 1.0;"), "{set}");
    }

    #[test]
    fn a_value_starts_at_a_tidy_number_for_the_models_size() {
        let cow = Places {
            bottom: -3.637,
            top: 2.763,
            centre: [1.2, -0.437, 0.0],
            height: 6.4,
            width: 10.4,
            size: 10.4,
            model_unit: None,
        };
        let bunny = Places {
            bottom: 0.033,
            top: 0.187,
            centre: [-0.017, 0.11, -0.0015],
            height: 0.154,
            width: 0.156,
            size: 0.156,
            model_unit: None,
        };
        for (start, on_cow, on_bunny) in [
            ("0.02 * size", "0.21", "0.0031"),
            ("bottom", "-3.64", "0.033"),
            ("centre_z", "0.0", "-0.0015"),
            ("0.5 * width", "5.2", "0.078"),
            ("bottom + 0.02 * height", "-3.51", "0.0361"),
            ("-(top - 1)", "-1.76", "0.813"),
        ] {
            let script = format!("// How.\n@starts_at({start})\noverride a: f32 = 1.0;{SDF}");
            for (places, value) in [(&cow, on_cow), (&bunny, on_bunny)] {
                let started = start_at(&script, places).unwrap();
                let expected = format!("// How.\noverride a: f32 = {value};{SDF}");
                assert_eq!(started, expected, "{start}");
            }
        }
    }
}
