//! The modules of an object: named texts of parameters and functions that its steps share.
//!
//! A step imports from them as from the library, such as `import object::wheel::{radius, rim};`.
//! They can import each other too. They have no `sdf`, so they never run by themselves.
//!
//! Outside the shader, a parameter of a module is called `wheel::radius`. Two modules, or a module
//! and a step, can therefore have parameters with the same name.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use wesl::{
    mangler::{EscapeMangler, Mangler},
    syntax::{ModulePath, PathOrigin},
};

use crate::{
    ScriptError, attributes,
    parameters::{self, Parameter},
    shaders, written,
};

mod renamed;

pub use renamed::with_module_renamed;

/// The name under which steps import an object's modules.
pub const OBJECT: &str = "object";

/// One module, and what is known of it before any step uses it.
#[derive(Debug)]
struct ObjectModule {
    /// The text as the user wrote it.
    written: String,
    /// The text without distill's own attributes, which the compiler does not know. This is empty if
    /// the module imports a name in a circle, which the compiler would follow forever.
    plain: String,
    /// The names of the other modules that this one uses, itself or through others. If it does not
    /// compile, these are only the ones that the compiler came to.
    uses: BTreeSet<String>,
    /// The parameters, with their names in the module, or why the module does not compile.
    parameters: Result<Vec<Parameter>, ScriptError>,
}

/// The modules of an object. If one does not compile, only what uses it does not compile either.
#[derive(Clone, Debug, Default)]
pub struct Modules(BTreeMap<String, Arc<ObjectModule>>);

/// Fails if a module cannot be called `name`, because no script could import it.
pub fn check_module_name(name: &str) -> Result<(), ScriptError> {
    let letters = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    if !name.starts_with(|c: char| c.is_ascii_lowercase()) || !name.chars().all(letters) {
        return Err(ScriptError::ModuleName(name.to_string()));
    }
    if !written::is_name(name) || ["self", "super", "package"].contains(&name) {
        return Err(ScriptError::ReservedModuleName(name.to_string()));
    }
    Ok(())
}

impl Modules {
    /// Compiles each of `written`, which are names with their text. Each is compiled by itself, so
    /// that a mistake is found at its own line, and also if no step uses the module.
    pub fn compile(written: &BTreeMap<String, String>) -> Self {
        let taken: Vec<_> = written
            .iter()
            .map(|(name, text)| (name.clone(), text, attributes::take(text)))
            .collect();
        let mut sources: Vec<_> = taken
            .iter()
            .map(|(name, text, taken)| {
                let plain = taken.as_ref().map_or(*text, |(plain, _)| plain);
                (name.clone(), plain.clone())
            })
            .collect();
        let paths: Vec<_> = (sources.iter())
            .map(|(name, plain)| (path(name), plain.as_str()))
            .collect();
        let circular: BTreeMap<_, ScriptError> = (shaders::circular_imports(&paths).into_iter())
            .filter_map(|(path, error)| Some((name_at(&path)?.to_string(), error.into())))
            .collect();
        for (name, plain) in &mut sources {
            if circular.contains_key(name) {
                plain.clear();
            }
        }
        let modules = taken.into_iter().zip(&sources);
        let modules = modules.map(|((name, text, taken), (_, plain))| {
            let attempt = shaders::compile_object_module(&name, &sources);
            let checked = check_module_name(&name).and_then(|()| {
                // The compiler saw no text for a circular module. What it says of one that uses it
                // is no mistake of that one.
                let mut used = attempt.modules.iter();
                match (
                    circular.get(&name),
                    used.find_map(|used| circular.get_key_value(used)),
                ) {
                    (Some(error), _) => Err(error.clone()),
                    (None, Some((cause, error))) => Err(ScriptError::of_module(cause, error)),
                    (None, None) => Ok(()),
                }
            });
            let parameters = checked.and(taken).and_then(|(_, said)| {
                let compiled = attempt.compiled?;
                // Those of the modules that it imports have other names, with their module.
                let is_own = |name: &str| said.iter().any(|said| said.name == name);
                let mut own = parameters::declared(&compiled.module, is_own)?;
                parameters::finish(&mut own, said, text)?;
                Ok(own)
            });
            let mut uses = attempt.modules;
            uses.remove(&name);
            let module = ObjectModule {
                written: text.clone(),
                plain: plain.clone(),
                uses,
                parameters,
            };
            (name, Arc::new(module))
        });
        Self(modules.collect()).blaming_the_cause()
    }

    /// Makes a module that uses a wrong one wrong too, with an error that names the one where the
    /// mistake is.
    fn blaming_the_cause(mut self) -> Self {
        let has_mistake = |module: &ObjectModule| match &module.parameters {
            // The compiler only finds a place for a mistake in the module itself.
            Err(ScriptError::Shader(error)) => error.location.is_some(),
            Err(_) => true,
            Ok(_) => false,
        };
        let blamed: Vec<_> = (self.0.iter())
            .filter(|(_, module)| !has_mistake(module))
            .filter_map(|(name, module)| {
                let mut others = self.used(&module.uses).0.into_iter();
                let (cause, wrong) = others.find(|(_, other)| has_mistake(other))?;
                let error = wrong.parameters.as_ref().err()?;
                let module = ObjectModule {
                    written: module.written.clone(),
                    plain: module.plain.clone(),
                    uses: module.uses.clone(),
                    parameters: Err(ScriptError::of_module(&cause, error)),
                };
                Some((name.clone(), Arc::new(module)))
            })
            .collect();
        self.0.extend(blamed);
        self
    }

    /// The parameters of the module `name`, with their names in the module. This is `None` if there
    /// is no such module, or if it does not compile.
    pub fn parameters(&self, name: &str) -> Option<&[Parameter]> {
        self.0.get(name)?.parameters.as_deref().ok()
    }

    /// Why the module `name` does not compile, if that is the case.
    pub fn error(&self, name: &str) -> Option<&ScriptError> {
        self.0.get(name)?.parameters.as_ref().err()
    }

    /// The parameters that the module `name` has if its text is `source`.
    pub(crate) fn parameters_with(
        &self,
        name: &str,
        source: &str,
    ) -> Result<Vec<Parameter>, ScriptError> {
        let written = self.written();
        let mut written: BTreeMap<_, _> = written
            .map(|(name, text)| (name.to_string(), text.to_string()))
            .collect();
        written.insert(name.to_string(), source.to_string());
        Self::compile(&written).0[name].parameters.clone()
    }

    /// The names of the other modules that the module `name` uses, itself or through others. If it does
    /// not compile, these are only the ones that the compiler came to.
    pub fn uses(&self, name: &str) -> Option<&BTreeSet<String>> {
        Some(&self.0.get(name)?.uses)
    }

    /// Fails if one of the modules does not compile.
    pub(crate) fn check(&self) -> Result<(), ScriptError> {
        for (name, module) in &self.0 {
            if let Err(error) = &module.parameters {
                return Err(ScriptError::of_module(name, error));
            }
        }
        Ok(())
    }

    /// Those in `names`, and all that they use. Names that are not of a module are left out.
    pub(crate) fn used(&self, names: &BTreeSet<String>) -> Self {
        let mut used = BTreeMap::new();
        let mut look_at: Vec<_> = names.iter().collect();
        while let Some(name) = look_at.pop() {
            if let Some(module) = self.0.get(name)
                && used.insert(name.clone(), module.clone()).is_none()
            {
                look_at.extend(&module.uses);
            }
        }
        Self(used)
    }

    /// Whether these were compiled from `written`, which are names with their text.
    pub fn are_of(&self, written: &BTreeMap<String, String>) -> bool {
        let written = written.iter();
        self.written()
            .eq(written.map(|(name, text)| (name.as_str(), text.as_str())))
    }

    /// The names and texts of the modules, as the user wrote them.
    pub(crate) fn written(&self) -> impl Iterator<Item = (&str, &str)> {
        (self.0.iter()).map(|(name, module)| (name.as_str(), module.written.as_str()))
    }

    /// The names and texts of the modules, for the compiler.
    pub(crate) fn plain(&self) -> Vec<(String, String)> {
        let modules = self.0.iter();
        modules
            .map(|(name, module)| (name.clone(), module.plain.clone()))
            .collect()
    }

    /// Finds the parameter that the compiler calls `wgsl` in a script that imports it.
    pub(crate) fn parameter_called(&self, wgsl: &str) -> Option<Parameter> {
        self.0.iter().find_map(|(module, contents)| {
            let mut parameters = contents.parameters.iter().flatten();
            let found = parameters.find(|p| wgsl_name(&full_name(module, &p.name)) == wgsl)?;
            Some(Parameter {
                name: full_name(module, &found.name),
                ..found.clone()
            })
        })
    }
}

/// The name of a module's parameter outside that module.
pub(crate) fn full_name(module: &str, parameter: &str) -> String {
    format!("{module}::{parameter}")
}

/// The name that the parameter called `full_name` has in `module`, if it is one of that module's.
pub(crate) fn name_in<'a>(module: &str, full_name: &'a str) -> Option<&'a str> {
    full_name.strip_prefix(module)?.strip_prefix("::")
}

/// How a script refers to the parameter `name`, which is a [`full_name`] if a module has it.
pub(crate) fn wesl_name(name: &str) -> String {
    match name.contains("::") {
        true => format!("{OBJECT}::{name}"),
        false => name.to_string(),
    }
}

/// Where the compiler finds the module `name`.
pub(crate) fn path(name: &str) -> ModulePath {
    ModulePath {
        origin: PathOrigin::Package(OBJECT.to_string()),
        components: vec![name.to_string()],
    }
}

/// The name of the module that the compiler looks for at `path`, if it is one of an object's.
pub(crate) fn name_at(path: &ModulePath) -> Option<&str> {
    match &path.origin {
        PathOrigin::Package(package) if shaders::own_name(package) == OBJECT => {
            path.components.first().map(String::as_str)
        }
        _ => None,
    }
}

/// Replaces the names that the compiler makes up in `message` by those that a script uses, such as
/// `object_wheel_rim` by `object::wheel::rim`. `is_module` tells whether there is a module at a
/// path.
pub(crate) fn with_wesl_names(message: &str, is_module: impl Fn(&ModulePath) -> bool) -> String {
    let of_a_name = |c: char| c.is_alphanumeric() || c == '_';
    let written = |word: &str| {
        let (path, name) = EscapeMangler.unmangle(word)?;
        is_module(&path).then(|| format!("{path}::{name}"))
    };
    let mut result = String::new();
    let mut rest = message;
    while let Some(start) = rest.find(of_a_name) {
        let (between, from_word) = rest.split_at(start);
        let end = from_word.find(|c| !of_a_name(c)).unwrap_or(from_word.len());
        let (word, after) = from_word.split_at(end);
        result += between;
        result += &written(word).unwrap_or_else(|| word.to_string());
        rest = after;
    }
    result + rest
}

/// What the compiler calls the parameter `name`, which is a [`full_name`] if a module has it.
pub(crate) fn wgsl_name(name: &str) -> String {
    match name.split_once("::") {
        Some((module, parameter)) => EscapeMangler.mangle(&path(module), parameter),
        None => name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Script;

    const WHEEL: &str = "// How wide it is.\n@min(1.0)\noverride radius: f32 = 50.0;\n\
        override unused: f32 = 1.0;\n\
        fn rim(r: f32) -> f32 { return r - radius; }";
    const BLADES: &str = "import object::wheel::rim;\noverride radius: f32 = 2.0;\n\
        fn blade(r: f32) -> f32 { return max(rim(r), radius); }";
    const STEP: &str = "import object::{wheel::radius, blades::blade};\n\
        override amount: f32 = 0.5;\n\
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return blade(p.x) + radius + amount; }";

    fn compiled<const N: usize>(modules: [(&str, &str); N]) -> Modules {
        Modules::compile(
            &modules
                .map(|(name, text)| (name.into(), text.into()))
                .into(),
        )
    }

    fn modules(wheel: &str, blades: &str) -> Modules {
        let modules = compiled([("wheel", wheel), ("blades", blades)]);
        modules.check().unwrap_or_else(|e| panic!("{e}"));
        modules
    }

    fn step(modules: &Modules) -> Script {
        Script::compile_with(STEP, modules).unwrap_or_else(|e| panic!("{e}"))
    }

    fn defaults(script: &Script) -> Vec<(&str, Option<f64>)> {
        let parameters = script.parameters().iter();
        parameters.map(|p| (p.name.as_str(), p.default)).collect()
    }

    /// `radius` is in both modules, and comes to the step from each.
    #[test]
    fn a_step_knows_which_module_a_parameter_is_from() {
        let script = step(&modules(WHEEL, BLADES));
        let of = |module: &str| script.parameters_of(module).collect::<Vec<_>>();
        assert_eq!(of("wheel"), ["radius"]);
        assert_eq!(of("blades"), ["radius"]);
        assert!(of("whee").is_empty());
        assert!(script.modules().iter().eq(["blades", "wheel"]));
    }

    /// Two modules can use the same name, and a step only has the parameters that it uses.
    #[test]
    fn a_step_has_the_parameters_it_uses() {
        let script = step(&modules(WHEEL, BLADES));
        let mut found = defaults(&script);
        found.sort_by_key(|(name, _)| *name);
        let expected = [
            ("amount", Some(0.5)),
            ("blades::radius", Some(2.0)),
            ("wheel::radius", Some(50.0)),
        ];
        assert_eq!(found, expected);
        let radius = (script.parameters().iter()).find(|p| p.name == "wheel::radius");
        assert_eq!(radius.unwrap().limits.min, Some(1.0));
        assert_eq!(radius.unwrap().about.as_deref(), Some("How wide it is."));
        // None of them is compiled in.
        assert!(script.values(&[]).unwrap().constants().is_empty());
    }

    #[test]
    fn a_number_in_a_module_changes_without_compiling() {
        let script = step(&modules(WHEEL, BLADES));
        let changed = modules(&WHEEL.replace("50.0", "45.0"), BLADES);
        let quick = script
            .with_numbers_of(STEP, &changed)
            .expect("only a number changed");
        assert!(quick.shares_programs(&script));
        assert_eq!(defaults(&quick), defaults(&step(&changed)));
        assert_ne!(quick.values(&[]).unwrap(), script.values(&[]).unwrap());

        // The step does not use this one, so nothing changes for it.
        let other = modules(&WHEEL.replace("= 1.0", "= 3.0"), BLADES);
        let same = script
            .with_numbers_of(STEP, &other)
            .expect("it does not use it");
        assert_eq!(same.values(&[]).unwrap(), script.values(&[]).unwrap());

        let code = modules(&WHEEL.replace("r - radius", "r + radius"), BLADES);
        assert!(script.with_numbers_of(STEP, &code).is_none());
    }

    #[test]
    fn a_mistake_is_found_in_its_module() {
        for (text, line) in [
            ("fn rim(r: f32) -> f32 {\n return r +; }", 2),
            ("fn rim(r: f32) -> f32 {\n return nothing; }", 2),
            ("fn rim(r: f32) -> f32 {\n return vec2(r); }", 2),
            (
                "fn rim(r: f32) -> f32 { return r; }\n@min(oops)\noverride a: f32 = 1.0;",
                2,
            ),
        ] {
            let wrong = compiled([("wheel", text), ("blades", BLADES)]);
            let error = wrong.error("wheel").expect("it is wrong");
            let location = error
                .location()
                .unwrap_or_else(|| panic!("{text}: {error}"));
            assert_eq!(location.line, line, "{text}: {error}");
            // Whatever uses it, also through another module, names the module with the mistake.
            let named = ScriptError::of_module("wheel", error);
            assert_eq!(wrong.error("blades"), Some(&named), "{text}");
            let step = Script::compile_with(STEP, &wrong).unwrap_err();
            assert_eq!(step, named, "{text}");
            assert_eq!(step.location(), None, "the mistake is not in the step");
        }
    }

    /// Some mistakes have no line.
    #[test]
    fn a_mistake_without_a_place_is_blamed_on_its_module_too() {
        let wheel = format!("{WHEEL}\n@unit(mm)\noverride half: f32 = radius * 0.5;");
        let wrong = compiled([("wheel", &wheel), ("blades", BLADES)]);
        let error = wrong.error("wheel").expect("a formula has no unit");
        assert_eq!(error.location(), None);
        let named = ScriptError::of_module("wheel", error);
        assert_eq!(wrong.error("blades"), Some(&named));
        assert_eq!(Script::compile_with(STEP, &wrong).unwrap_err(), named);
    }

    /// The compiler reports a parameter that another module declares as if it were the module's own.
    #[test]
    fn a_mistake_is_not_taken_for_one_of_a_module_that_uses_it() {
        let wheel = WHEEL.replace("override radius", "@id(1) override radius");
        let on_blades = "import object::blades::blade;\n\
            fn all(r: f32) -> f32 { return blade(r); }";
        let blades = "import object::wheel::radius;\n\
            fn blade(r: f32) -> f32 { return r - radius; }";
        let wrong = compiled([("wheel", &wheel), ("blades", blades), ("all", on_blades)]);
        let error = ScriptError::ParameterId("radius".into());
        assert_eq!(wrong.error("wheel"), Some(&error));
        let named = ScriptError::of_module("wheel", &error);
        assert_eq!(wrong.error("blades"), Some(&named));
        assert_eq!(wrong.error("all"), Some(&named));

        // Two that use each other.
        let wheel = format!(
            "import object::blades::blade;\n{wheel}\nfn two() -> f32 {{ return blade(1.0); }}"
        );
        let wrong = compiled([("wheel", &wheel), ("blades", blades)]);
        assert_eq!(wrong.error("wheel"), Some(&error));
        assert_eq!(wrong.error("blades"), Some(&named));
    }

    #[test]
    fn a_module_says_which_others_it_uses() {
        let cart = "import object::wheel::rim;\nfn cart() -> f32 { return rim(1.0); }";
        let wheel = "fn rim(r: f32) -> f32 { return r; }";
        let written = [("wheel", wheel), ("cart", cart)];
        let written = written.map(|(name, text)| (name.to_string(), text.to_string()));
        let all = Modules::compile(&written.into());
        assert_eq!(all.uses("wheel"), Some(&BTreeSet::new()));
        assert_eq!(all.uses("cart"), Some(&["wheel".to_string()].into()));
    }

    #[test]
    fn a_wrong_module_only_stops_what_uses_it() {
        let wrong = compiled([("wheel", WHEEL), ("blades", "fn blade() {")]);
        assert!(wrong.error("blades").is_some() && wrong.error("wheel").is_none());
        let uses_wheel = "import object::wheel::rim;\n\
            fn sdf(p: vec3<f32>, d: f32) -> f32 { return rim(d); }";
        let script = Script::compile_with(uses_wheel, &wrong).unwrap();
        assert!(script.with_numbers_of(uses_wheel, &wrong).is_some());
    }

    /// A module that is stopped by another also stops those that only use a part of it that is right.
    #[test]
    fn a_mistake_reaches_every_module_that_depends_on_it() {
        let rim = "import object::blades::blade;\n\
            fn thin(d: f32) -> f32 { return d; }\n\
            fn thick(d: f32) -> f32 { return blade(d); }";
        let tyre = "import object::rim::thin;\nfn tyre(d: f32) -> f32 { return thin(d); }";
        let wrong = compiled([("blades", "fn blade() {"), ("rim", rim), ("tyre", tyre)]);
        let named = ScriptError::of_module("blades", wrong.error("blades").unwrap());
        assert_eq!(wrong.error("rim"), Some(&named));
        assert_eq!(wrong.error("tyre"), Some(&named));
    }

    /// A step and a module can use the name of a module for something of their own.
    #[test]
    fn a_name_in_common_with_a_wrong_module_is_not_a_use_of_it() {
        let rim = "import object::wheel::radius;\n\
            fn thin(d: f32) -> f32 { let blades = d; return blades - radius; }";
        let wrong = compiled([("wheel", WHEEL), ("blades", "fn blade() {"), ("rim", rim)]);
        assert_eq!(wrong.error("rim"), None);
        let step = "import object::rim::thin;\n\
            fn sdf(p: vec3<f32>, d: f32) -> f32 { let blades = thin(d); return blades; }";
        let script = Script::compile_with(step, &wrong).unwrap_or_else(|e| panic!("{e}"));
        // It does not matter to the step what else is in that module.
        let other = compiled([("wheel", WHEEL), ("blades", BLADES), ("rim", rim)]);
        assert!(script.with_numbers_of(step, &other).is_some());

        // A use does not need an import.
        let inline = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return object::blades::blade(d); }";
        let error = Script::compile_with(inline, &wrong).unwrap_err();
        assert!(matches!(error, ScriptError::Module { name, .. } if name == "blades"));
    }

    #[test]
    fn names_are_those_that_a_script_can_import() {
        for name in ["wheel", "blade_2", "distill"] {
            assert_eq!(check_module_name(name), Ok(()), "{name}");
        }
        for name in ["", "Wheel", "2nd", "two words", "a::b", "_x", "räder"] {
            let error = ScriptError::ModuleName(name.into());
            assert_eq!(check_module_name(name), Err(error));
        }
        for name in ["fn", "layout", "super"] {
            let error = ScriptError::ReservedModuleName(name.into());
            assert_eq!(check_module_name(name), Err(error));
        }
        // An object's file can hold any name.
        let wrong = compiled([("a::b", WHEEL)]);
        let error = ScriptError::ModuleName("a::b".into());
        assert_eq!(wrong.error("a::b"), Some(&error));
    }

    /// Parameters with a formula or a unit, and modules that import each other in a circle.
    #[test]
    fn formulas_units_and_circles() {
        let wheel = "import object::blades::blade;\n@unit(mm)\noverride radius: f32 = 50.0;\n\
            override half: f32 = radius * 0.5;\n\
            fn rim(r: f32) -> f32 { return r - half; }\n\
            fn other(r: f32) -> f32 { return blade(r); }";
        let script = step(&modules(wheel, BLADES));
        let half = (script.parameters().iter()).find(|p| p.name == "wheel::half");
        assert_eq!(half.unwrap().formula.as_deref(), Some("radius * 0.5"));
        script.values(&[]).unwrap();
    }

    /// The compiler would follow these forever.
    #[test]
    fn a_name_imported_in_a_circle_is_a_mistake() {
        let uses = |module: &str| {
            format!("import {module}::rim;\nfn edge(r: f32) -> f32 {{ return rim(r); }}")
        };
        let (wheel, blades) = (uses("object::blades"), uses("super::wheel"));
        let itself = uses("package::itself");
        let fine = uses("object::wheel")
            .replace("rim", "edge as other")
            .replace("return edge as", "return");
        let wrong = compiled([
            ("wheel", &wheel),
            ("blades", &blades),
            ("itself", &itself),
            (
                "user",
                &format!("{fine}\nfn half() -> f32 {{ return 0.5; }}"),
            ),
            (
                "far",
                "import object::user::half;\nfn far() -> f32 { return half(); }",
            ),
        ]);
        for name in ["wheel", "blades", "itself"] {
            let error = wrong.error(name).expect("it is wrong");
            assert_eq!(
                error.location().map(|at| at.line),
                Some(1),
                "{name}: {error}"
            );
            assert!(
                error.to_string().contains("`rim` is imported in a circle"),
                "{error}"
            );
            let step = format!(
                "import object::{name}::edge;\nfn sdf(p: vec3<f32>, d: f32) -> f32 {{ return edge(d); }}"
            );
            let named = ScriptError::of_module(name, error);
            assert_eq!(Script::compile_with(&step, &wrong).unwrap_err(), named);
        }
        // One uses `wheel` for something that is declared there, and the other uses that one.
        let wheel = ScriptError::of_module("wheel", wrong.error("wheel").unwrap());
        assert_eq!(wrong.error("user"), Some(&wheel));
        assert_eq!(wrong.error("far"), Some(&wheel));
        for own in ["self", "package::main"] {
            let step = uses(own).replace("edge(r", "sdf(p: vec3<f32>, r");
            let error = Script::compile(&step).unwrap_err();
            assert_eq!(error.location().map(|at| at.line), Some(1), "{error}");
        }
    }

    /// A name can pass through a module that only imports it.
    #[test]
    fn an_imported_name_can_be_imported_again() {
        let step =
            "import object::blades::rim;\nfn sdf(p: vec3<f32>, d: f32) -> f32 { return rim(d); }";
        Script::compile_with(step, &modules(WHEEL, BLADES)).unwrap_or_else(|e| panic!("{e}"));
    }

    /// A missing module, or a missing name in one, is reported at the step.
    #[test]
    fn a_wrong_import_is_the_step_s_mistake() {
        let error = |step: &str| Script::compile_with(step, &modules(WHEEL, BLADES)).unwrap_err();
        let missing =
            error(&format!("// A wheel.\n{STEP}").replace("wheel::radius", "whel::radius"));
        assert_eq!(missing.to_string(), "2:17: the object has no module `whel`");
        let reserved = error("import object::layout::radius;\nconst R = radius;");
        assert_eq!(
            reserved.to_string(),
            "1:16: the object has no module `layout`"
        );
        let step = "import object::{wheel::radius, blades::{blade, edge}};\n\
            fn sdf(p: vec3<f32>, d: f32) -> f32 { return blade(d) + radius + edge; }";
        assert_eq!(
            error(step).to_string(),
            "1:48: `object::blades` has nothing called `edge`"
        );
        let step = "import object::wheel::rim;\n\
            fn sdf(p: vec3<f32>, d: f32) -> f32 {\n return rim(d, 1.0);\n}";
        assert_eq!(
            error(step).to_string(),
            "3:9: incorrect number of arguments to `object::wheel::rim`, expected `1`, got `2`"
        );
        let no_such_name = error(&STEP.replace("wheel::radius", "wheel::radios"));
        assert_eq!(no_such_name.location().map(|at| at.line), Some(3));

        let blades = BLADES.replace("wheel", "whel");
        let wrong = compiled([("wheel", WHEEL), ("blades", &blades)]);
        let error = wrong.error("blades").unwrap().to_string();
        assert_eq!(error, "1:16: the object has no module `whel`");
    }
}
