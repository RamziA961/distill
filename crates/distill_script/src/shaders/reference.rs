//! Describes the library to people and agents who write scripts: what each shader is for, and which
//! functions it has. All of it comes from the comments in the shaders, so there is nothing else to
//! keep up to date.

use std::sync::LazyLock;

use wesl::syntax::{GlobalDeclaration, TranslationUnit};
use wgsl_parse::lexer::{Lexer, Token};

use super::{LIBRARY, PACKAGE, ShaderFile};

/// The shaders of the library that a script can import, as `distill::<name>`.
pub const SCRIPT_MODULES: [&str; 6] = ["sdf", "space", "noise", "pattern", "lattice", "script"];

/// The start of each line of a function's docs. Only functions meant for scripts have such docs.
const DOCS: &str = "///";

/// The line before and after each example in a function's docs.
const FENCE: &str = "```";

/// What a script or shader is for, in one line: the first paragraph of the comment at its top. This
/// is `None` if there is no such comment.
pub fn summary(source: &str) -> Option<String> {
    paragraphs(source).next()
}

/// The paragraphs of the comment at the top of a script or shader, each as one line.
pub fn paragraphs(source: &str) -> impl Iterator<Item = String> {
    let lines = opening_comment(source);
    let paragraphs: Vec<String> = lines
        .split(|line| line.is_empty())
        .filter(|lines| !lines.is_empty())
        .map(|lines| lines.join(" "))
        .collect();
    paragraphs.into_iter()
}

/// A function of the library that a script can use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    /// The shader that it is in, which is one of [`SCRIPT_MODULES`].
    pub module: &'static str,
    /// The name that a script calls it by.
    pub name: String,
    /// What it does.
    pub about: String,
    /// Its parameters, in order.
    pub inputs: Vec<Input>,
    /// The type that it returns.
    pub output: String,
    /// Examples of its use. Each is the body of a script's `sdf`.
    pub examples: Vec<String>,
}

/// A parameter of a function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    /// The parameter's name.
    pub name: String,
    /// Its type in WGSL, such as `vec3<f32>`.
    pub ty: String,
}

impl Function {
    /// How it is declared, such as `sphere(p: vec3<f32>, r: f32) -> f32`.
    pub fn signature(&self) -> String {
        let inputs = self.inputs.iter();
        let inputs: Vec<_> = inputs
            .map(|input| format!("{}: {}", input.name, input.ty))
            .collect();
        format!("{}({}) -> {}", self.name, inputs.join(", "), self.output)
    }

    /// Its full name, such as `distill::sdf::sphere`.
    pub fn path(&self) -> String {
        format!("{PACKAGE}::{}::{}", self.module, self.name)
    }

    /// A call of the function by its full path, with the names of its parameters as arguments.
    /// It needs no import, so it cannot clash with anything that the script imports or declares.
    pub fn call(&self) -> String {
        let inputs: Vec<_> = self.inputs.iter().map(|input| &*input.name).collect();
        format!("{}({})", self.path(), inputs.join(", "))
    }
}

/// Every function that a script can use, in the order of [`SCRIPT_MODULES`]. The app lists these
/// beside the editor. They are the functions with a `///` comment.
pub fn functions() -> &'static [Function] {
    static FUNCTIONS: LazyLock<Vec<Function>> = LazyLock::new(|| {
        let modules = SCRIPT_MODULES.iter().flat_map(|module| {
            let file = LIBRARY.iter().find(|file| file.name == *module);
            let source = file.expect("it is in the library").source;
            // The tests read every module, so this cannot fail.
            read(module, source).unwrap_or_else(|wrong| panic!("distill::{module}: {wrong}"))
        });
        modules.collect()
    });
    &FUNCTIONS
}

/// The documented functions in `source`, which is the source of `module`, or what is wrong with
/// their docs. Only these functions may have `///` docs. The docs must say what the function
/// does, and then give one or more examples between lines of [`FENCE`].
fn read(module: &'static str, source: &str) -> Result<Vec<Function>, String> {
    let unit: TranslationUnit = source.parse().map_err(|error| format!("{error}"))?;
    let mut functions = Vec::new();
    let mut documenting = 0;
    for declaration in &unit.global_declarations {
        let GlobalDeclaration::Function(function) = declaration.node() else {
            continue;
        };
        let attributes = function.attributes.iter().map(|a| a.span().start);
        let start = attributes.fold(declaration.span().start, usize::min);
        let mut docs: Vec<&str> = (source[..start].lines().rev())
            .map_while(|line| line.trim().strip_prefix(DOCS))
            .map(|line| line.strip_prefix(' ').unwrap_or(line).trim_end())
            .collect();
        if docs.is_empty() {
            continue;
        }
        documenting += docs.len();
        docs.reverse();
        let name = function.ident.to_string();
        let (about, examples) = parts(&docs).map_err(|wrong| format!("`{name}` {wrong}"))?;
        let inputs = function.parameters.iter().map(|input| Input {
            name: input.ident.to_string(),
            ty: input.ty.to_string(),
        });
        functions.push(Function {
            module,
            inputs: inputs.collect(),
            output: (function.return_type.as_ref()).map_or_else(String::new, |ty| ty.to_string()),
            name,
            about,
            examples,
        });
    }
    let documented = |line: &&str| line.trim().starts_with(DOCS);
    match source.lines().filter(documented).count() {
        lines if lines == documenting => Ok(functions),
        _ => Err(format!("`{DOCS}` is on something other than a function")),
    }
}

/// Splits a function's `docs` into the description and the examples.
fn parts(docs: &[&str]) -> Result<(String, Vec<String>), &'static str> {
    let mut about = Vec::new();
    let mut examples = Vec::new();
    // Splitting at the fences gives text and examples in turn. The first and last parts are
    // text.
    let parts: Vec<_> = docs.split(|line| *line == FENCE).collect();
    if parts.len().is_multiple_of(2) {
        return Err("has an example that does not end");
    }
    for (index, part) in parts.into_iter().enumerate() {
        match index % 2 {
            0 => about.extend(part.iter().copied().filter(|line| !line.is_empty())),
            _ => examples.push(part.join("\n")),
        }
    }
    match (about.is_empty(), examples.is_empty()) {
        (true, _) => Err("does not say what it does"),
        (_, true) => Err("has no example"),
        _ => Ok((about.join(" "), examples)),
    }
}

/// Makes a whole script from `example`, which is the body of its `sdf` function. Whatever the
/// example uses from the library is imported.
pub fn example_script(example: &str) -> String {
    let mut script = String::new();
    for module in SCRIPT_MODULES {
        let used: Vec<&str> = functions()
            .iter()
            .filter(|function| function.module == module && calls(example, &function.name))
            .map(|function| function.name.as_str())
            .collect();
        match used[..] {
            [] => {}
            [one] => script += &format!("import {PACKAGE}::{module}::{one};\n"),
            _ => script += &format!("import {PACKAGE}::{module}::{{{}}};\n", used.join(", ")),
        }
    }
    script += "\nfn sdf(p: vec3<f32>, d: f32) -> f32 {\n";
    for line in example.lines() {
        script += &format!("    {line}\n");
    }
    script + "}\n"
}

/// Whether `code` calls the function `name`.
fn calls(code: &str, name: &str) -> bool {
    let tokens: Vec<Token> = Lexer::new(code)
        .map_while(Result::ok)
        .map(|(_, token, _)| token)
        .collect();
    tokens.windows(2).any(|pair| {
        matches!(&pair[0], Token::Ident(called) if called == name) && pair[1] == Token::SymParenLeft
    })
}

/// Everything that a script author needs to know about one shader of the library, as text: the
/// comment at its top, and each function with its description. Agents get this as a page to read.
/// Examples are whole scripts, because they can use other shaders too.
pub fn reference(file: &ShaderFile) -> String {
    let mut out = String::new();
    for line in opening_comment(file.source) {
        out += format!("// {line}").trim_end();
        out += "\n";
    }
    for function in functions().iter().filter(|f| f.module == file.name) {
        out += &format!("\n{DOCS} {}\n", function.about);
        for example in &function.examples {
            out += &format!("{DOCS}\n{DOCS} {FENCE}\n");
            for line in example_script(example).lines() {
                out += format!("{DOCS} {line}").trim_end();
                out += "\n";
            }
            out += &format!("{DOCS} {FENCE}\n");
        }
        out += &format!("fn {};\n", function.signature());
    }
    out
}

/// The lines of the `//` comment that `source` opens with, without the `//`. Blank comment lines
/// become empty lines. `///` docs do not count as an opening comment.
fn opening_comment(source: &str) -> Vec<&str> {
    source
        .lines()
        .map(str::trim)
        .take_while(|line| line.starts_with("//") && !line.starts_with("///"))
        .map(|line| {
            let text = line.trim_start_matches("//");
            text.strip_prefix(' ').unwrap_or(text).trim_end()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODULE: &str = "// Shapes.\n// Second line.\n//\n// More.\n\nconst MOST: u32 = 8u;\n\n\
        /// A ball,\n/// round.\n///\n/// ```\n/// // A ball.\n/// return ball(p, 0.5);\n/// ```\n\
        fn ball(\n    p: vec3<f32>,\n    r: f32,\n) -> f32 { return length(p) - r; }\n\n\
        // The host's.\nfn hidden() {}\n";

    #[test]
    fn the_summary_is_the_opening_paragraph() {
        assert_eq!(summary(MODULE).as_deref(), Some("Shapes. Second line."));
        assert_eq!(summary("fn sdf() {}"), None);
        assert_eq!(summary("/// Docs.\nfn f() {}"), None);
    }

    #[test]
    fn a_documented_function_is_read_and_a_helper_is_not() {
        let [ball] = &read("sdf", MODULE).unwrap()[..] else {
            panic!("one is documented");
        };
        assert_eq!(ball.about, "A ball, round.");
        assert_eq!(ball.examples, ["// A ball.\nreturn ball(p, 0.5);"]);
        assert_eq!(ball.signature(), "ball(p: vec3<f32>, r: f32) -> f32");
        assert_eq!(ball.call(), "distill::sdf::ball(p, r)");
    }

    #[test]
    fn docs_that_leave_something_out_are_refused() {
        let wrong = |from: &str, to: &str| {
            assert!(MODULE.contains(from), "{from}");
            read("sdf", &MODULE.replace(from, to)).unwrap_err()
        };
        let example = "/// ```\n/// // A ball.\n/// return ball(p, 0.5);\n/// ```\n";
        assert_eq!(wrong(example, ""), "`ball` has no example");
        assert_eq!(
            wrong("/// A ball,\n/// round.\n", ""),
            "`ball` does not say what it does"
        );
        assert_eq!(
            wrong("0.5);\n/// ```\n", "0.5);\n"),
            "`ball` has an example that does not end"
        );
        // Such docs would otherwise be lost without any message.
        for (from, to) in [("fn ball", "\nfn ball"), ("const", "/// Most.\nconst")] {
            assert!(wrong(from, to).contains("other than a function"));
        }
    }

    /// These are the same scripts that the app shows and copies.
    #[test]
    fn every_example_compiles_and_calls_its_function() {
        for function in functions() {
            for example in &function.examples {
                let script = example_script(example);
                crate::Script::compile(&script).unwrap_or_else(|e| panic!("{e}\n{script}"));
                assert!(calls(example, &function.name), "{}", function.name);
            }
        }
    }

    /// The call is compiled with its inputs declared, which is left to the script's author.
    #[test]
    fn every_call_compiles() {
        for function in functions() {
            let inputs = function.inputs.iter();
            let inputs: String = inputs
                .map(|input| format!("var<private> {}: {};\n", input.name, input.ty))
                .collect();
            // Put the call in a function of its own, because `sdf` already has parameters.
            let call = function.call();
            let script = format!(
                "{inputs}fn call() {{ let given = {call}; }}\n\
                 fn sdf(at: vec3<f32>, given: f32) -> f32 {{ call(); return given; }}"
            );
            crate::Script::compile(&script).unwrap_or_else(|e| panic!("{e}\n{script}"));
        }
    }

    /// The whole script shown in the `script` module's docs must compile, or it would teach
    /// something wrong.
    #[test]
    fn the_script_guide_compiles() {
        let guide = crate::shaders::LIBRARY
            .iter()
            .find(|m| m.name == "script")
            .unwrap();
        let lines = opening_comment(guide.source);
        let start = lines
            .iter()
            .position(|l| l.starts_with("    import"))
            .unwrap();
        let end = start + lines[start..].iter().position(|l| *l == "    }").unwrap();
        let script: String = lines[start..=end]
            .iter()
            .map(|line| format!("{}\n", line.strip_prefix("    ").unwrap_or(line)))
            .collect();
        crate::Script::compile(&script).unwrap_or_else(|e| panic!("{e}\n{script}"));
    }

    /// Takes the examples out of the reference, as an agent would.
    #[test]
    fn the_examples_in_the_reference_are_scripts_that_compile() {
        let mut examples = 0;
        for module in SCRIPT_MODULES {
            let file = LIBRARY.iter().find(|file| file.name == module).unwrap();
            let reference = reference(file);
            let docs: Vec<&str> = (reference.lines())
                .filter_map(|line| line.strip_prefix(DOCS))
                .map(|line| line.strip_prefix(' ').unwrap_or(line))
                .collect();
            for example in docs.split(|line| *line == FENCE).skip(1).step_by(2) {
                let script = example.join("\n");
                crate::Script::compile(&script).unwrap_or_else(|e| panic!("{e}\n{script}"));
                examples += 1;
            }
        }
        let all = functions().iter().map(|function| function.examples.len());
        assert_eq!(examples, all.sum::<usize>());
    }

    #[test]
    fn every_module_is_documented() {
        for name in SCRIPT_MODULES {
            let file = LIBRARY.iter().find(|file| file.name == name).unwrap();
            assert!(
                summary(file.source).is_some(),
                "{name} does not say what it is for"
            );
            assert!(
                functions().iter().any(|function| function.module == name),
                "{name}"
            );
        }
        let script = LIBRARY.iter().find(|file| file.name == "script").unwrap();
        let reference = reference(script);
        assert!(reference.contains("\nfn blur(p: vec3<f32>, radius: f32) -> f32;\n"));
        assert!(!reference.contains("@group") && !reference.contains("write_output"));
    }
}
