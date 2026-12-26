//! What a script says of its parameters besides their types and defaults, read from the
//! parsed script: attributes of distill's own on their `override`s, and the comments above.
//!
//! - `@choices(Union, Subtraction)` names what the values 0, 1 and on of a whole number stand for.
//! - `@starts_at(bottom + 0.02 * height)` says what the value starts at when the script is
//!   added as a step, worked out from the model then by [`start_at`].
//!
//! WGSL knows neither, so they are blanked out before a script is compiled, everything else
//! staying where it was. Any other that WGSL does not know is refused.

use wesl::syntax::{
    Attribute, BinaryOperator, Declaration, DeclarationKind, Expression, ExpressionNode,
    GlobalDeclaration, LiteralExpression, TranslationUnit, UnaryOperator,
};

use crate::{Parameter, ParameterType, ScriptError, SourceLocation};

const CHOICES: &str = "choices";
const STARTS_AT: &str = "starts_at";

/// How far a model reaches, in model units: what a `@starts_at` is worked out from.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Places {
    pub bottom: f64,
    pub top: f64,
    pub centre: [f64; 3],
    pub height: f64,
    /// The longer of its sides across, along x or z.
    pub width: f64,
    /// Its longest side.
    pub size: f64,
}

impl Places {
    /// The place or size a script calls `name`.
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

    /// `value` rounded to about a thousandth of the size.
    fn rounded(&self, value: f64) -> f64 {
        let decimals = (3.0 - self.size.log10().floor()).clamp(0.0, 12.0) as usize;
        let rounded: f64 = format!("{value:.decimals$}")
            .parse()
            .expect("it was written as a number");
        // Not -0.
        rounded + 0.0
    }
}

/// What a script says of one of its parameters.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Said {
    pub(crate) name: String,
    pub(crate) about: Option<String>,
    pub(crate) choices: Vec<String>,
}

impl Said {
    /// What `declaration`, parsed from `parsed_from` on in `source` and starting at `start`,
    /// says.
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
        };
        for attribute in &declaration.attributes {
            let Attribute::Custom(custom) = attribute.node() else {
                continue;
            };
            let arguments = custom.arguments.as_deref().unwrap_or_default();
            let at = parsed_from + attribute.span().start;
            match custom.name.as_str() {
                CHOICES => said.choices = choices(source, at, arguments)?,
                STARTS_AT => {
                    // Worked out from any model, to tell that it can be.
                    starts_at(source, at, arguments, &Places::default())?;
                }
                // The compiler would refuse it too, but without saying where it is.
                name => {
                    let message = format!(
                        "a parameter has no `@{name}`; it may have `@{CHOICES}` or `@{STARTS_AT}`"
                    );
                    return Err(wrong(source, at, message));
                }
            }
        }
        Ok(said)
    }
}

/// `source` without distill's own attributes, and what it says of its parameters. One that
/// does not parse is given back as it is, for the compiler to say why.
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

/// Adds what is `said` of them to `parameters`, refusing choices that do not suit theirs.
pub(crate) fn describe(parameters: &mut [Parameter], said: Vec<Said>) -> Result<(), ScriptError> {
    for Said {
        name,
        about,
        choices,
    } in said
    {
        let Some(parameter) = parameters.iter_mut().find(|p| p.name == name) else {
            continue;
        };
        parameter.about = about;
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

/// `source`, a script that compiles, for a model that reaches as far as `places`: each
/// parameter with a `@starts_at` has what that comes to as its default, in its place.
pub fn start_at(source: &str, places: &Places) -> Result<String, ScriptError> {
    let Ok(unit) = source.parse::<TranslationUnit>() else {
        return Ok(source.to_string());
    };
    let mut started = source.to_string();
    let overrides: Vec<_> = overrides(&unit).collect();
    // From the last, so the places of those before stay as they are.
    for (_, declaration) in overrides.into_iter().rev() {
        for attribute in &declaration.attributes {
            let (Attribute::Custom(custom), Some(default)) =
                (attribute.node(), &declaration.initializer)
            else {
                continue;
            };
            if custom.name != STARTS_AT {
                continue;
            }
            let place = attribute.span().range();
            let arguments = custom.arguments.as_deref().unwrap_or_default();
            let value = starts_at(source, place.start, arguments, places)?;
            let value = format!("{:?}", places.rounded(value));
            started.replace_range(default.span().range(), &value);
            // With the rest of its line.
            let after = &source[place.end..];
            let space = after.len() - after.trim_start().len();
            started.replace_range(place.start..place.end + space, "");
        }
    }
    Ok(started)
}

/// The parameters `unit` declares, each with where its declaration starts.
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

/// The comment on the lines right above `offset` in `source`, as one line.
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

/// The names `@choices` at `at` gives.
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

/// What `@starts_at` at `at` comes to for a model that reaches as far as `places`.
fn starts_at(
    source: &str,
    at: usize,
    arguments: &[ExpressionNode],
    places: &Places,
) -> Result<f64, ScriptError> {
    let value = match arguments {
        [value] => worked_out(value, places),
        _ => None,
    };
    value.ok_or_else(|| {
        let message = "`@starts_at` takes a sum of numbers and `bottom`, `top`, `centre_x`, \
                       `centre_y`, `centre_z`, `height`, `width` and `size`, as in \
                       `@starts_at(bottom + 0.02 * height)`";
        wrong(source, at, message.to_string())
    })
}

fn worked_out(expression: &ExpressionNode, places: &Places) -> Option<f64> {
    Some(match expression.node() {
        Expression::Literal(LiteralExpression::AbstractInt(value)) => *value as f64,
        Expression::Literal(LiteralExpression::AbstractFloat(value)) => *value,
        Expression::Parenthesized(inner) => worked_out(&inner.expression, places)?,
        Expression::Unary(unary) if unary.operator == UnaryOperator::Negation => {
            -worked_out(&unary.operand, places)?
        }
        Expression::Binary(binary) => {
            let left = worked_out(&binary.left, places)?;
            let right = worked_out(&binary.right, places)?;
            match binary.operator {
                BinaryOperator::Addition => left + right,
                BinaryOperator::Subtraction => left - right,
                BinaryOperator::Multiplication => left * right,
                _ => return None,
            }
        }
        _ => places.named(&word(expression)?)?,
    })
}

/// `expression`, if it is a word on its own.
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

    /// Each mistake is told of on its own line, or by the parameter it is about.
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

    /// The attributes leave every other error where it was.
    #[test]
    fn an_error_after_an_attribute_keeps_its_place() {
        let script = "@starts_at(top) override a: f32 = nope;\n";
        let error = compile(script).unwrap_err();
        let place = error.location().unwrap();
        assert_eq!((place.line, place.column), (1, 35), "{error}");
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
        };
        let bunny = Places {
            bottom: 0.033,
            top: 0.187,
            centre: [-0.017, 0.11, -0.0015],
            height: 0.154,
            width: 0.156,
            size: 0.156,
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
