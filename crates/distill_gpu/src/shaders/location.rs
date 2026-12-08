//! Finds where in a module's own source an error is, when the compiler only knows where it
//! is in the WGSL that `wesl` produced from it.
//!
//! `wesl` prints the module afresh: comments and blank lines are gone and expressions are
//! reformatted, so offsets do not carry over. Declarations do: the root module's names are
//! not mangled. An error is placed by finding the declaration it is in, then the same text
//! within that declaration of the source.

use std::fmt;

/// A position in a source, both counted from 1. Columns count characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceLocation {
    pub line: u32,
    pub column: u32,
}

impl fmt::Display for SourceLocation {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.column)
    }
}

impl SourceLocation {
    /// The location of byte `offset` in `text`, or `None` if it is past the end or inside a
    /// character.
    pub(crate) fn of_offset(text: &str, offset: usize) -> Option<Self> {
        let before = text.get(..offset)?;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        Some(Self {
            line: before.matches('\n').count() as u32 + 1,
            column: before[line_start..].chars().count() as u32 + 1,
        })
    }
}

/// Keywords that start a module-scope declaration followed by its name.
const DECLARATION_KEYWORDS: [&str; 5] = ["fn", "const", "override", "struct", "alias"];

/// Where in `source` the text at `start..end` of `compiled` is, given that `compiled` is
/// `wesl`'s output for `source`. Falls back to the start of the enclosing declaration when
/// the text itself was reformatted, and gives up outside the source's own declarations.
pub(crate) fn map_to_source(
    compiled: &str,
    start: usize,
    end: usize,
    source: &str,
) -> Option<SourceLocation> {
    let (compiled_declaration, name) = declarations(compiled)
        .take_while(|(offset, _)| *offset <= start)
        .last()?;
    let source_declaration = declarations(source)
        .find(|(_, n)| *n == name)
        .map(|(offset, _)| offset)?;

    let snippet = compiled.get(start..end).unwrap_or("").trim();
    let found = (!snippet.is_empty())
        .then(|| {
            // The same occurrence within the declaration: the nth in the compiled text is
            // the nth in the source.
            let nth = compiled[compiled_declaration..start]
                .matches(snippet)
                .count();
            source[source_declaration..]
                .match_indices(snippet)
                .nth(nth)
                .map(|(i, _)| source_declaration + i)
        })
        .flatten();
    SourceLocation::of_offset(source, found.unwrap_or(source_declaration))
}

/// Whether `text` declares `name` at module scope.
pub(crate) fn declares(text: &str, name: &str) -> bool {
    declarations(text).any(|(_, n)| n == name)
}

/// Every module-scope declaration in `text` that names itself: where its keyword starts
/// and its name, in order. Declarations start at the beginning of a line, after any
/// attributes, as `wesl` prints them and as scripts are written; `var<...>` included.
fn declarations(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut depth = 0i32;
    let mut offset = 0;
    text.split_inclusive('\n').filter_map(move |line| {
        let line_start = offset;
        offset += line.len();
        let at_top = depth == 0;
        depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
        let code = line.split("//").next().unwrap_or("");
        if !at_top {
            return None;
        }
        // Skip attributes such as `@compute @workgroup_size(4, 4, 4)`.
        let mut rest = code.trim_start();
        while let Some(attribute) = rest.strip_prefix('@') {
            let name_end = attribute
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(attribute.len());
            rest = &attribute[name_end..];
            if let Some(arguments) = rest.strip_prefix('(') {
                rest = arguments.split_once(')').map_or("", |(_, after)| after);
            }
            rest = rest.trim_start();
        }
        let keyword_start = line_start + (line.len() - rest.len());
        let after_keyword = DECLARATION_KEYWORDS
            .iter()
            .find_map(|k| {
                rest.strip_prefix(k)
                    .filter(|r| r.starts_with(char::is_whitespace))
            })
            .or_else(|| {
                let var = rest.strip_prefix("var")?;
                let var = match var.strip_prefix('<') {
                    Some(inner) => inner.split_once('>')?.1,
                    None => var,
                };
                var.starts_with(char::is_whitespace).then_some(var)
            })?
            .trim_start();
        let name_end = after_keyword
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(after_keyword.len());
        (name_end > 0).then(|| (keyword_start, &after_keyword[..name_end]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_become_lines_and_columns() {
        let text = "ab\ncdé\nf";
        assert_eq!(
            SourceLocation::of_offset(text, 0),
            Some(SourceLocation { line: 1, column: 1 })
        );
        assert_eq!(
            SourceLocation::of_offset(text, 8),
            Some(SourceLocation { line: 3, column: 1 })
        );
        // After the two-byte é.
        assert_eq!(
            SourceLocation::of_offset(text, 7),
            Some(SourceLocation { line: 2, column: 4 })
        );
    }

    #[test]
    fn declarations_are_found_at_module_scope_only() {
        let text = "// fn not_this\n@group(0) @binding(1)\nvar<uniform> grid: Grid;\n\
                    override amount: f32 = 1.0;\n@compute @workgroup_size(4, 4, 4)\n\
                    fn main() {\n    const inner = 1.0;\n}\nstruct S { a: f32 }\n";
        let names: Vec<_> = declarations(text).map(|(_, name)| name).collect();
        assert_eq!(names, ["grid", "amount", "main", "S"]);
    }

    #[test]
    fn text_is_found_again_in_its_declaration() {
        let source = "// A comment\n\nfn a() -> f32 {\n    return 1.0;\n}\n\n\
                      fn b(x: f32) -> f32 {\n    // why\n    return x + nope + nope;\n}\n";
        let compiled = "fn a() -> f32 {\n    return 1.0;\n}\nfn b(x: f32) -> f32 {\n    \
                        return x + nope + nope;\n}\n";
        let second = compiled.rfind("nope").unwrap();
        assert_eq!(
            map_to_source(compiled, second, second + 4, source),
            Some(SourceLocation {
                line: 9,
                column: 23
            })
        );
    }

    #[test]
    fn reformatted_text_falls_back_to_its_declaration() {
        let source = "\n\nfn b(x: f32) -> f32 {\n    return (x+1.0);\n}\n";
        let compiled = "fn b(x: f32) -> f32 {\n    return (x + 1.0);\n}\n";
        let start = compiled.find("x + 1.0").unwrap();
        assert_eq!(
            map_to_source(compiled, start, start + 7, source),
            Some(SourceLocation { line: 3, column: 1 })
        );
    }

    #[test]
    fn declarations_from_other_modules_are_not_placed() {
        let source = "fn b() {}\n";
        let compiled = "fn distill_sdf__1sphere() {}\nfn b() {}\n";
        assert_eq!(map_to_source(compiled, 3, 10, source), None);
    }
}
