//! Changes the name of a module in the texts that import it.

use wesl::syntax::TranslationUnit;
use wgsl_parse::lexer::Token;

use super::OBJECT;
use crate::written::{Spanned, tokens};

/// What a path to one of the object's modules starts with. In a module, `super` and `package` are the
/// object too. In a step they lead to no module.
const ROOTS: [&str; 3] = [OBJECT, "super", "package"];

/// The text `source`, in which the module `from` is now called `to`. Only its name in imports and
/// paths changes, so names of other things and comments stay as they are. This is `None` if the
/// syntax of `source` is wrong, because it is then unclear what is a path.
///
/// If `to` already means something else in the text, `from` stays the name to use there, as in
/// `import object::to as from;`.
pub fn with_module_renamed(source: &str, from: &str, to: &str) -> Option<String> {
    if !source.contains(from) {
        return Some(source.to_string());
    }
    source.parse::<TranslationUnit>().ok()?;
    let tokens = tokens(source);
    let word = |token: &Spanned| &source[token.0..token.2];
    let is_taken = tokens.iter().any(|token| word(token) == to);

    let mut places = Vec::new();
    // Whether `from` by itself is the start of a path, because the module itself is imported.
    let mut is_imported = false;
    let mut import: Option<Import> = None;
    for (index, token) in tokens.iter().enumerate() {
        let next = tokens.get(index + 1).map(|(_, token, _)| token);
        if let Some(open) = &mut import {
            let named = open.names_module(&token.1, word(token), from);
            if token.1 == Token::SymSemicolon {
                import = None;
            }
            if !named {
                continue;
            }
            // By itself, the name is also the one to use in the rest of the text.
            let is_whole = !matches!(next, Some(Token::SymColonColon | Token::KwAs));
            is_imported |= is_whole;
            let new = match is_whole && is_taken {
                true => format!("{to} as {from}"),
                false => to.to_string(),
            };
            places.push((token, new));
        } else if token.1 == Token::KwImport {
            import = Some(Import::default());
        } else if word(token) == from && next == Some(&Token::SymColonColon) {
            let before = |count: usize| index.checked_sub(count).map(|index| &tokens[index]);
            let is_start = before(1).is_none_or(|(_, token, _)| *token != Token::SymColonColon);
            let is_full = !is_start
                && before(2).is_some_and(|token| ROOTS.contains(&word(token)))
                && before(3).is_none_or(|(_, token, _)| *token != Token::SymColonColon);
            if is_full || (is_start && is_imported && !is_taken) {
                places.push((token, to.to_string()));
            }
        }
    }

    let mut renamed = source.to_string();
    for ((start, _, end), new) in places.into_iter().rev() {
        renamed.replace_range(*start..*end, &new);
    }
    Some(renamed)
}

/// How far an `import` has been read.
#[derive(Default)]
struct Import {
    /// The names of the path so far: `object` and `wheel` for `object::{wheel::`.
    path: Vec<String>,
    /// How much of the path is in front of each `{` that is open.
    braces: Vec<usize>,
}

impl Import {
    /// Reads `token`, which is written as `word`. Returns whether it is the name of the object's
    /// `module`.
    fn names_module(&mut self, token: &Token, word: &str, module: &str) -> bool {
        match token {
            Token::SymBraceLeft => self.braces.push(self.path.len()),
            Token::SymComma => self.path.truncate(self.braces.last().copied().unwrap_or(0)),
            Token::SymBraceRight => self.path.truncate(self.braces.pop().unwrap_or(0)),
            Token::SymColonColon | Token::SymSemicolon => {}
            _ => {
                self.path.push(word.to_string());
                return matches!(&self.path[..], [root, name] if ROOTS.contains(&&**root) && name == module);
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use crate::{Modules, Script, with_module_renamed};

    const WHEEL: &str =
        "override radius: f32 = 50.0;\nfn rim(r: f32) -> f32 { return r - radius; }";

    /// Each text is a step's, or a module's that a step uses. It is given before and after `wheel`
    /// is called `gear`, and has to compile both times.
    #[track_caller]
    fn check(before: &str, after: &str) {
        let renamed = with_module_renamed(before, "wheel", "gear");
        assert_eq!(renamed.as_deref(), Some(after));
        for (text, wheel) in [(before, "wheel"), (after, "gear")] {
            let (step, blades) = match text.contains("fn sdf") {
                true => (text, ""),
                false => (
                    "fn sdf(p: vec3<f32>, d: f32) -> f32 { return object::blades::blade(d); }",
                    text,
                ),
            };
            let modules = [(wheel, WHEEL), ("blades", blades)];
            let modules = modules.map(|(name, text)| (name.to_string(), text.to_string()));
            let script = Script::compile_with(step, &Modules::compile(&modules.into()));
            let script = script.unwrap_or_else(|error| panic!("{text}: {error}"));
            assert!(script.modules().contains(wheel), "{text}");
        }
    }

    #[test]
    fn every_way_to_import_from_a_module_follows_its_name() {
        for (before, after) in [
            ("import object::wheel::rim;", "import object::gear::rim;"),
            (
                "import object::{blades, wheel::{radius, rim}};",
                "import object::{blades, gear::{radius, rim}};",
            ),
            (
                "import {distill::sdf::{sphere}, object::wheel::rim};",
                "import {distill::sdf::{sphere}, object::gear::rim};",
            ),
            (
                "import object :: /* wheel */ wheel::rim as wheel;\nfn rim(r: f32) -> f32 { return wheel(r); }",
                "import object :: /* wheel */ gear::rim as wheel;\nfn rim(r: f32) -> f32 { return wheel(r); }",
            ),
        ] {
            let sdf = "\nfn sdf(p: vec3<f32>, d: f32) -> f32 { return rim(d); } // The wheel";
            check(&format!("{before}{sdf}"), &format!("{after}{sdf}"));
        }
    }

    #[test]
    fn a_path_without_an_import_follows_the_name() {
        check(
            "fn sdf(p: vec3<f32>, d: f32) -> f32 { let wheel = d; return object::wheel::rim(wheel); }",
            "fn sdf(p: vec3<f32>, d: f32) -> f32 { let wheel = d; return object::gear::rim(wheel); }",
        );
    }

    #[test]
    fn a_path_from_an_imported_module_follows_the_name() {
        check(
            "import object::wheel;\nfn sdf(p: vec3<f32>, d: f32) -> f32 { return wheel::rim(d); }",
            "import object::gear;\nfn sdf(p: vec3<f32>, d: f32) -> f32 { return gear::rim(d); }",
        );
        check(
            "import object::wheel as w;\nfn sdf(p: vec3<f32>, d: f32) -> f32 { return w::rim(d); }",
            "import object::gear as w;\nfn sdf(p: vec3<f32>, d: f32) -> f32 { return w::rim(d); }",
        );
    }

    /// Otherwise `gear` would be two things in the text.
    #[test]
    fn a_text_that_uses_the_new_name_keeps_the_old_one() {
        check(
            "import object::wheel;\nimport distill::sdf as gear;\n\
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return wheel::rim(gear::sphere(p, d)); }",
            "import object::gear as wheel;\nimport distill::sdf as gear;\n\
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return wheel::rim(gear::sphere(p, d)); }",
        );
    }

    /// In a module, these are paths to the other modules as well.
    #[test]
    fn paths_from_one_module_to_another_follow_the_name() {
        for root in ["object", "super", "package"] {
            for text in [
                "import ROOT::wheel::rim;\nfn blade(r: f32) -> f32 { return rim(r); }",
                "fn blade(r: f32) -> f32 { return ROOT::wheel::rim(r); }",
            ] {
                let before = text.replace("ROOT", root);
                check(&before, &before.replace("wheel", "gear"));
            }
        }
    }

    #[test]
    fn what_is_not_the_module_stays() {
        for text in [
            "override wheel: f32 = 1.0; // object::wheel::rim",
            "import distill::wheel::rim;",
            "import object::blades::wheel;\nfn a() -> f32 { return distill::object::wheel::b; }",
            // This does not mention the module, so it does not matter that it is wrong.
            "fn sdf( {",
        ] {
            let renamed = with_module_renamed(text, "wheel", "gear");
            assert_eq!(renamed.as_deref(), Some(text));
        }
    }

    #[test]
    fn a_text_with_a_syntax_error_is_not_changed() {
        let text = "import object::wheel::rim;\nfn sdf( {";
        assert_eq!(with_module_renamed(text, "wheel", "gear"), None);
    }
}
