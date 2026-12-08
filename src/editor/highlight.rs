//! Colours for script source in the editor.
//!
//! Tokens come from `wgsl-parse`, the lexer `wesl` compiles scripts with, so the colours
//! follow the same grammar as the compiler: WESL's `import` included. The lexer skips
//! whitespace and comments; whatever lies between its tokens is one or the other.

use std::ops::Range;

use bevy_egui::egui::{
    self, Color32, TextFormat,
    text::{ByteIndex, LayoutJob, LayoutSection},
};
use wgsl_parse::lexer::{Lexer, Token};

/// What a stretch of source is, for colouring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Comment,
    Keyword,
    Type,
    Number,
    Attribute,
    Plain,
}

/// Splits `text` into stretches of one kind, covering all of it in order. Text the lexer
/// refuses, as when a line is half typed, is plain.
pub(super) fn classify(text: &str) -> Vec<(Range<usize>, Kind)> {
    let mut spans = Spans::default();
    let mut after_attribute_sign = false;
    for item in Lexer::new(text) {
        let (start, kind, end) = match item {
            Ok((start, token, end)) => {
                let kind = if after_attribute_sign {
                    Kind::Attribute
                } else {
                    kind_of(&token)
                };
                after_attribute_sign = token == Token::SymAttr;
                (start, kind, end)
            }
            Err((start, _, end)) => {
                after_attribute_sign = false;
                (start, Kind::Plain, end)
            }
        };
        spans.gap_until(text, start);
        spans.push(start..end, kind);
    }
    spans.gap_until(text, text.len());
    spans.0
}

#[derive(Default)]
struct Spans(Vec<(Range<usize>, Kind)>);

impl Spans {
    fn end(&self) -> usize {
        self.0.last().map_or(0, |(range, _)| range.end)
    }

    /// Adds `range`, joining it to the last stretch when they are of the same kind.
    fn push(&mut self, range: Range<usize>, kind: Kind) {
        match self.0.last_mut() {
            Some((last, last_kind)) if *last_kind == kind && last.end == range.start => {
                last.end = range.end;
            }
            _ => self.0.push((range, kind)),
        }
    }

    /// Covers what lies between the last token and `end`: whitespace, then comments if
    /// there are any (with whatever whitespace lies between them).
    fn gap_until(&mut self, text: &str, end: usize) {
        let start = self.end();
        if start >= end {
            return;
        }
        let gap = &text[start..end];
        let comments = start + (gap.len() - gap.trim_start().len());
        if comments > start {
            self.push(start..comments, Kind::Plain);
        }
        if comments < end {
            self.push(comments..end, Kind::Comment);
        }
    }
}

fn kind_of(token: &Token) -> Kind {
    match token {
        Token::KwImport | Token::KwAs | Token::KwSelf | Token::KwSuper | Token::KwPackage => {
            Kind::Keyword
        }
        Token::SymAttr => Kind::Attribute,
        Token::Ident(name) if is_type_name(name) => Kind::Type,
        token if token.is_keyword() => Kind::Keyword,
        token if token.is_numeric_literal() => Kind::Number,
        _ => Kind::Plain,
    }
}

/// Whether `name` is one of WGSL's predeclared types, which the lexer leaves as names.
fn is_type_name(name: &str) -> bool {
    const NAMED: [&str; 9] = [
        "bool", "f16", "f32", "i32", "u32", "array", "atomic", "ptr", "sampler",
    ];
    const SUFFIXES: [&str; 5] = ["", "f", "h", "i", "u"];
    let size = |c: u8| (b'2'..=b'4').contains(&c);
    if NAMED.contains(&name) || name.starts_with("texture_") {
        return true;
    }
    // vec3, vec3f, mat4x4, mat4x4f...
    let suffix = match (name.strip_prefix("vec"), name.strip_prefix("mat")) {
        (Some(rest), _) if rest.bytes().next().is_some_and(size) => &rest[1..],
        (_, Some(rest)) if matches!(rest.as_bytes(), [a, b'x', b, ..] if size(*a) && size(*b)) => {
            &rest[3..]
        }
        _ => return false,
    };
    SUFFIXES.contains(&suffix)
}

/// Lays out `text` in the editor's font, coloured, with line `error_line` (counted from
/// 1) marked.
pub(super) fn layout(ui: &egui::Ui, text: &str, error_line: Option<u32>) -> LayoutJob {
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let palette = Palette::new(ui.visuals());
    let marked = error_line.and_then(|line| line_range(text, line));

    let mut job = LayoutJob {
        text: text.to_string(),
        ..Default::default()
    };
    for (range, kind) in classify(text) {
        for (range, on_marked_line) in split_at(range, marked.clone()) {
            job.sections.push(LayoutSection {
                leading_space: 0.0,
                byte_range: ByteIndex(range.start)..ByteIndex(range.end),
                format: TextFormat {
                    font_id: font.clone(),
                    color: palette.colour(kind),
                    background: if on_marked_line {
                        palette.marked_line
                    } else {
                        Color32::TRANSPARENT
                    },
                    ..Default::default()
                },
            });
        }
    }
    job
}

struct Palette {
    dark: bool,
    text: Color32,
    marked_line: Color32,
}

impl Palette {
    fn new(visuals: &egui::Visuals) -> Self {
        Self {
            dark: visuals.dark_mode,
            text: visuals.text_color(),
            marked_line: visuals.error_fg_color.gamma_multiply(0.25),
        }
    }

    fn colour(&self, kind: Kind) -> Color32 {
        let (dark, light) = match kind {
            Kind::Comment => ((130, 130, 130), (120, 120, 120)),
            Kind::Keyword => ((198, 120, 221), (150, 40, 170)),
            Kind::Type => ((86, 182, 194), (20, 120, 140)),
            Kind::Number => ((209, 154, 102), (170, 90, 20)),
            Kind::Attribute => ((229, 192, 123), (140, 110, 0)),
            Kind::Plain => return self.text,
        };
        let (r, g, b) = if self.dark { dark } else { light };
        Color32::from_rgb(r, g, b)
    }
}

/// Splits `range` where `line` starts and ends, saying of each piece whether it is on it.
fn split_at(range: Range<usize>, line: Option<Range<usize>>) -> Vec<(Range<usize>, bool)> {
    let Some(line) = line else {
        return vec![(range, false)];
    };
    let mut cuts = vec![range.start, range.end];
    cuts.extend(
        [line.start, line.end]
            .into_iter()
            .filter(|cut| range.contains(cut)),
    );
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .map(|pair| (pair[0]..pair[1], line.contains(&pair[0])))
        .collect()
}

/// The bytes of line `line` of `text`, counted from 1, without its line break.
fn line_range(text: &str, line: u32) -> Option<Range<usize>> {
    let mut start = 0;
    for _ in 1..line {
        start += text[start..].find('\n')? + 1;
    }
    let end = text[start..]
        .find('\n')
        .map_or(text.len(), |end| start + end);
    Some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(&str, Kind)> {
        classify(text)
            .into_iter()
            .map(|(range, kind)| (&text[range], kind))
            .collect()
    }

    #[test]
    fn source_is_classified() {
        assert_eq!(
            kinds("override r: f32 = 0.5; // radius\n"),
            [
                ("override", Kind::Keyword),
                (" r: ", Kind::Plain),
                ("f32", Kind::Type),
                (" = ", Kind::Plain),
                ("0.5", Kind::Number),
                ("; ", Kind::Plain),
                ("// radius\n", Kind::Comment),
            ]
        );
    }

    #[test]
    fn wesl_imports_and_attributes_are_coloured() {
        assert_eq!(
            kinds("import distill::sdf::sphere;"),
            [
                ("import", Kind::Keyword),
                (" distill::sdf::sphere;", Kind::Plain),
            ]
        );
        assert_eq!(
            kinds("@compute fn"),
            [
                ("@compute", Kind::Attribute),
                (" ", Kind::Plain),
                ("fn", Kind::Keyword),
            ]
        );
    }

    #[test]
    fn predeclared_types_are_told_from_names() {
        for name in ["vec3", "vec3f", "mat4x4", "mat2x3h", "texture_3d", "u32"] {
            assert!(is_type_name(name), "{name}");
        }
        for name in ["vec", "vec5", "vec3x", "mat4", "mat4x", "letter", "f32x"] {
            assert!(!is_type_name(name), "{name}");
        }
    }

    #[test]
    fn every_half_typed_prefix_is_covered_in_order() {
        // As if each example were typed out a character at a time.
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/scripts");
        for entry in std::fs::read_dir(dir).unwrap() {
            let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            for (end, _) in text.char_indices() {
                let prefix = &text[..end];
                let mut covered = 0;
                for (range, _) in classify(prefix) {
                    assert_eq!(range.start, covered, "{prefix:?}");
                    covered = range.end;
                }
                assert_eq!(covered, prefix.len(), "{prefix:?}");
            }
        }
    }

    #[test]
    fn stretches_are_split_at_the_marked_line() {
        assert_eq!(
            split_at(0..10, Some(3..6)),
            [(0..3, false), (3..6, true), (6..10, false)]
        );
        assert_eq!(split_at(4..5, Some(3..6)), [(4..5, true)]);
        assert_eq!(split_at(0..3, Some(3..6)), [(0..3, false)]);
        assert_eq!(split_at(0..3, None), [(0..3, false)]);
    }

    #[test]
    fn a_line_is_found_by_number() {
        let text = "a\nbc\n\nd";
        assert_eq!(line_range(text, 1), Some(0..1));
        assert_eq!(line_range(text, 2), Some(2..4));
        assert_eq!(line_range(text, 3), Some(5..5));
        assert_eq!(line_range(text, 4), Some(6..7));
        assert_eq!(line_range(text, 5), None);
    }
}
