//! What is wrong with a script, placed in its text: each problem that comes from one place in
//! the script is a note there, as in a code editor.

use std::ops::Range;

use bevy_egui::egui;
use distill_bevy::StepError;
use distill_gpu::{ENTRY_FUNCTION, ScriptError, SourceLocation};
use wgsl_parse::lexer::{Lexer, Token};

/// How bad what a note says is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Severity {
    /// The step cannot run as it is written.
    Error,
    /// It runs, but its result may not be right.
    Warning,
}

impl Severity {
    pub(super) fn color(self, visuals: &egui::Visuals) -> egui::Color32 {
        match self {
            Self::Error => visuals.error_fg_color,
            Self::Warning => visuals.warn_fg_color,
        }
    }
}

/// Something to say about a place in a script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Note {
    pub(super) severity: Severity,
    pub(super) message: String,
    /// The bytes of the script it is about, within one line.
    pub(super) span: Range<usize>,
}

impl Note {
    /// The bytes of the line of `text` it is on, without its line break.
    pub(super) fn line(&self, text: &str) -> Range<usize> {
        let start = text[..self.span.start].rfind('\n').map_or(0, |at| at + 1);
        let end = text[start..].find('\n').map_or(text.len(), |at| start + at);
        start..end
    }
}

/// What is wrong with a script: the notes that have a place in it, and what has none.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Problems {
    pub(super) notes: Vec<Note>,
    pub(super) elsewhere: Vec<String>,
}

impl Problems {
    /// What is wrong with the script `text`, given why it does not compile, why its step
    /// does not run, and whether the surface it leaves may have `holes`.
    pub(super) fn of(
        text: &str,
        compile: Option<&ScriptError>,
        step: Option<&StepError>,
        holes: bool,
    ) -> Self {
        let mut problems = Self::default();
        if let Some(error) = compile {
            problems.add(text, error);
        }
        match step {
            // Of the last version that compiled, if this one does not.
            Some(StepError::Script(_)) if compile.is_some() => {}
            Some(StepError::Script(error)) => problems.add(text, error),
            Some(error) => problems.elsewhere.push(error.to_string()),
            None => {}
        }
        if holes && let Some(span) = declaration(text, &Token::KwFn, ENTRY_FUNCTION) {
            problems.notes.push(Note {
                severity: Severity::Warning,
                message: "there may be holes after this step, where the surface is finer than \
                          the grid"
                    .to_string(),
                span,
            });
        }
        problems
    }

    fn add(&mut self, text: &str, error: &ScriptError) {
        match place(text, error) {
            Some(span) => self.notes.push(Note {
                severity: Severity::Error,
                message: match error {
                    // Without its line and column, which its place says.
                    ScriptError::Shader(error) => error.message.clone(),
                    ScriptError::Attribute { message, .. } => message.clone(),
                    error => error.to_string(),
                },
                span,
            }),
            None => self.elsewhere.push(error.to_string()),
        }
    }
}

/// The part of `text` that `error` is about, if it is about one.
fn place(text: &str, error: &ScriptError) -> Option<Range<usize>> {
    match error {
        ScriptError::Shader(error) => at(text, error.location?),
        ScriptError::Attribute { location, .. } => at(text, (*location)?),
        ScriptError::MissingEntry(_) => declaration(text, &Token::KwFn, ENTRY_FUNCTION),
        ScriptError::MissingParameter(name)
        | ScriptError::InvalidValue { name, .. }
        | ScriptError::NotAChoice { name, .. }
        | ScriptError::PastLimits { name, .. }
        | ScriptError::LimitsOf { name, .. }
        | ScriptError::ChoicesOf { name, .. }
        | ScriptError::ParameterId(name)
        | ScriptError::UnsupportedParameter { name, .. } => {
            declaration(text, &Token::KwOverride, name)
        }
        ScriptError::UnknownParameter(_) | ScriptError::Pipeline(_) => None,
    }
}

/// The word at `location` in `text`, or the character there if it is no word. At the end of
/// a line, the last character on it.
fn at(text: &str, location: SourceLocation) -> Option<Range<usize>> {
    let mut start = 0;
    for _ in 1..location.line {
        start += text[start..].find('\n')? + 1;
    }
    let line = text[start..].lines().next().unwrap_or("");
    let column = location.column.saturating_sub(1) as usize;
    let (offset, _) = (line.char_indices().nth(column)).or(line.char_indices().last())?;
    let rest = &line[offset..];
    let word = rest.find(|c: char| !(c.is_alphanumeric() || c == '_'));
    let length = match word {
        Some(0) => rest.chars().next().map_or(0, char::len_utf8),
        Some(end) => end,
        None => rest.len(),
    };
    Some(start + offset..start + offset + length)
}

/// The name in `text` where `keyword` declares `name`.
fn declaration(text: &str, keyword: &Token, name: &str) -> Option<Range<usize>> {
    let mut declaring = false;
    for item in Lexer::new(text) {
        let Ok((start, token, end)) = item else {
            declaring = false;
            continue;
        };
        if declaring && matches!(&token, Token::Ident(found) if found == name) {
            return Some(start..end);
        }
        declaring = token == *keyword;
    }
    None
}

#[cfg(test)]
mod tests {
    use distill_gpu::Script;

    use super::*;

    /// The words the notes on `text` are about, each with what it says, and what has no place.
    fn problems<'a>(text: &'a str, given: &[(&str, f64)]) -> (Vec<(&'a str, String)>, Vec<String>) {
        let (compile, step) = match Script::compile(text) {
            Ok(script) => (None, script.values(given).err().map(StepError::Script)),
            Err(error) => (Some(error), None),
        };
        let Problems { notes, elsewhere } =
            Problems::of(text, compile.as_ref(), step.as_ref(), false);
        let notes = notes.into_iter();
        (
            notes.map(|note| (&text[note.span], note.message)).collect(),
            elsewhere,
        )
    }

    #[test]
    fn a_compile_error_is_noted_on_the_word_it_is_at() {
        let text = "// Grows it.\nfn sdf(p: vec3<f32>, d: f32) -> f32 {\n    return d - amuont;\n}";
        let (notes, elsewhere) = problems(text, &[]);
        assert_eq!(elsewhere, [""; 0]);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].0, "amuont", "{notes:?}");
    }

    #[test]
    fn a_missing_value_is_noted_where_it_is_declared() {
        let text = "// amount\noverride amount: f32;\n\
                    fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }";
        let (notes, _) = problems(text, &[]);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].0, "amount");
        let span = declaration(text, &Token::KwOverride, "amount").unwrap();
        assert_eq!(span.start, "// amount\noverride ".len(), "not the comment");
    }

    #[test]
    fn a_value_not_in_the_script_has_no_place_in_it() {
        let text = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }";
        let (notes, elsewhere) = problems(text, &[("gone", 1.0)]);
        assert!(notes.is_empty());
        assert_eq!(elsewhere.len(), 1);
    }

    #[test]
    fn what_was_wrong_with_the_last_version_is_not_said_of_one_that_does_not_compile() {
        let text = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return wrong; }";
        let compile = Script::compile(text).unwrap_err();
        let step = StepError::Script(ScriptError::MissingParameter("size".into()));
        let found = Problems::of(text, Some(&compile), Some(&step), false);
        assert_eq!((found.notes.len(), found.elsewhere.len()), (1, 0));
    }

    #[test]
    fn holes_are_a_warning_on_the_scripts_function() {
        let text = "fn other() {}\nfn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }";
        let found = Problems::of(text, None, None, true);
        let [note] = &found.notes[..] else {
            panic!("{found:?}");
        };
        assert_eq!(note.severity, Severity::Warning);
        assert_eq!(&text[note.span.clone()], "sdf");
        assert_eq!(note.line(text), 14..text.len());
    }

    #[test]
    fn a_place_past_the_end_of_a_line_is_its_last_character() {
        let location = |line, column| SourceLocation { line, column };
        assert_eq!(at("ab\ncd", location(1, 9)), Some(1..2));
        assert_eq!(at("a\u{e9}b = 1", location(1, 1)), Some(0..4));
        assert_eq!(at("ab\n\ncd", location(2, 1)), None);
        assert_eq!(at("ab", location(4, 1)), None);
    }
}
