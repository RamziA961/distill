//! Compiles and checks the scripts that users write. This runs on the CPU, so a script can be
//! checked on every edit, without a GPU. The `step` module then runs it on the GPU.

use std::{collections::BTreeSet, sync::Arc};

use distill_core::ModelUnit;
use naga::{Expression, Function, Handle, Module, ScalarKind, TypeInner};

use crate::{
    attributes,
    modules::{Modules, name_in, wgsl_name},
    parameters::{self, Parameter, ParameterType, ScriptValues},
    shaders::{self, Compiled, ShaderError},
    written::{self, Form},
};

/// The name of the function that every script must have.
pub const ENTRY_FUNCTION: &str = "sdf";

/// The code that runs a script's `sdf`. It is added after the script and the code that loads its
/// values, not before, so that errors in the script keep their own line numbers.
const HOST_ENTRY: &str = include_str!("shaders/script_entry.wesl");

/// The same for a script that runs at a list of points instead of on a grid.
const POINTS_ENTRY: &str = include_str!("shaders/script_points.wesl");

/// Where `script_input.wesl` binds how long a model unit is, which only lengths in real units read.
const MODEL_UNIT: naga::ResourceBinding = naga::ResourceBinding {
    group: 3,
    binding: 5,
};

/// Why a script cannot run. The app shows this to the user, beside the line that [`Self::location`]
/// gives.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ScriptError {
    #[error(transparent)]
    Shader(#[from] ShaderError),
    #[error(
        "a script must define `fn {ENTRY_FUNCTION}(p: vec3<f32>, d: f32) -> f32`{}",
        .0.as_deref().map(|found| format!("; found `{found}`")).unwrap_or_default()
    )]
    MissingEntry(Option<String>),
    #[error("the script has no parameter named `{0}`")]
    UnknownParameter(String),
    #[error("parameter `{0}` has no default, so it needs a value")]
    MissingParameter(String),
    #[error("parameter `{name}` is {ty}, which {value} is not")]
    InvalidValue {
        name: String,
        ty: ParameterType,
        value: f64,
    },
    #[error("parameter `{name}` takes {choices}, which {value} is not")]
    NotAChoice {
        name: String,
        /// The available choices, such as "0 (add) or 1 (cut)".
        choices: String,
        value: f64,
    },
    #[error(
        "parameter `{name}` is set {limits}, which {value} is not; to go past that, write it in \
         the script"
    )]
    PastLimits {
        name: String,
        /// The limits as text, such as "from 0 to 1".
        limits: String,
        value: f64,
    },
    #[error(
        "parameter `{name}` is {ty}; `@min`, `@max` and `@nudge` are for numbers, and are to be \
         ones it can hold"
    )]
    LimitsOf { name: String, ty: ParameterType },
    #[error("parameter `{name}` is {ty}; `@choices` are for u32 and i32")]
    ChoicesOf { name: String, ty: ParameterType },
    #[error("parameter `{name}` is {ty}; `@unit` is for lengths, which are f32")]
    UnitOf { name: String, ty: ParameterType },
    #[error(
        "parameter `{0}` is worked out from others, which are in model units already, so leave \
         its `@unit` out"
    )]
    UnitOfFormula(String),
    /// One of distill's own attributes is not written correctly.
    #[error("{}{message}", .location.map(|at| format!("{at}: ")).unwrap_or_default())]
    Attribute {
        message: String,
        location: Option<crate::shaders::SourceLocation>,
    },
    #[error("parameter `{0}` has an `@id`; scripts set parameters by name, so leave the `@id` out")]
    ParameterId(String),
    #[error("parameter `{name}` is {ty}; parameters must be f32, i32, u32 or bool")]
    UnsupportedParameter { name: String, ty: String },
    /// A module that the script imports is wrong, so the mistake is not in the script itself.
    #[error("module `{name}` does not compile: {error}")]
    Module { name: String, error: Box<Self> },
    #[error(
        "a module cannot be called `{0}`: use lowercase letters, digits and `_`, and start with \
         a letter"
    )]
    ModuleName(String),
    #[error(
        "a module cannot be called `{0}`, because WGSL reserves that word; add to it or use another"
    )]
    ReservedModuleName(String),
    /// The GPU refused the step. The earlier checks should have caught any mistake in the script
    /// or its values, so this is a bug in distill or in the driver.
    #[error("the GPU refused the script: {0}")]
    Pipeline(String),
}

impl ScriptError {
    /// What is wrong with a script that uses the module `name`, given what is wrong with that.
    pub(crate) fn of_module(name: &str, error: &Self) -> Self {
        match error {
            Self::Module { .. } => error.clone(),
            _ => Self::Module {
                name: name.to_string(),
                error: Box::new(error.clone()),
            },
        }
    }

    /// Where the mistake is in the script. This is `None` if it is not in one place, or if it could
    /// not be found.
    pub fn location(&self) -> Option<crate::shaders::SourceLocation> {
        match self {
            Self::Shader(error) => error.location,
            Self::Attribute { location, .. } => *location,
            _ => None,
        }
    }
}

/// A user's script that was compiled and found to be correct.
///
/// A script is a small shader with a function called `sdf`:
///
/// ```wgsl
/// fn sdf(p: vec3<f32>, d: f32) -> f32
/// ```
///
/// The GPU calls it for each point `p`, with the distance `d` that the steps before it left there.
/// It returns the new distance. Its parameters are the `override` declarations, such as
/// `override height: f32 = 0.5;`. It can also use a library of shapes and patterns: see
/// [`shaders::script`] for all the rules.
///
/// To run a script, get values for its parameters from [`Self::values`], and make a
/// [`ScriptStep`](crate::ScriptStep).
#[derive(Clone, Debug)]
pub struct Script {
    /// The script with the code that loads its values, but without the entry points that run it.
    loading: Arc<str>,
    /// The modules of its object that it uses, whose parameters are loaded in the same way.
    object: Arc<[(String, String)]>,
    /// The names of the modules that the compiler read for it.
    modules: Arc<BTreeSet<String>>,
    /// The compiled script, including the entry points that run it.
    pub(crate) shader: Arc<Compiled>,
    /// The forms of the script and of the modules that it uses.
    forms: Vec<Form>,
    /// See [`Self::wording`].
    wording: u64,
    parameters: Vec<Parameter>,
    /// The parameters that are read from a uniform as the script runs, in the uniform's order.
    /// The others are built into its pipelines.
    loaded: Vec<Parameter>,
    uses: Uses,
}

impl Script {
    /// Compiles `source` and checks that it is a valid script. This does not use the GPU, and is
    /// quick enough to do on every edit.
    ///
    /// An error in the script's own code comes with its line and column: see
    /// [`ScriptError::location`]. Some type errors are reported at the place that the wrong value
    /// comes from. For a `return` of the wrong type, that can be the parameter that it returns, and
    /// not the `return` itself.
    pub fn compile(source: &str) -> Result<Self, ScriptError> {
        Self::compile_with(source, &Modules::default())
    }

    /// Does the same as [`Self::compile`], for a script that can import from `modules`, those of its
    /// object. The parameters that it uses of them become its own, with names such as
    /// `wheel::radius`.
    pub fn compile_with(source: &str, modules: &Modules) -> Result<Self, ScriptError> {
        // Compile the script on its own first. A missing or wrong `sdf` is then reported as
        // such, and not as an error in the entry point that is added later.
        let written = source;
        let (source, said) = attributes::take(source)?;
        let attempt = shaders::compile_with(&source, &[], &modules.plain());
        let modules = modules.used(&attempt.modules);
        // A mistake in a module is not one of the script.
        modules.check()?;
        let alone = attempt.compiled?.module;
        check_entry(&alone)?;
        let uses = Uses::of(&alone);

        // The library has no overrides, so these are the script's or its object's. What a module
        // says of its own is known already.
        let mut own = parameters::declared(&alone, |_| true)?;
        let mut imported = Vec::new();
        own.retain(
            |parameter| match modules.parameter_called(&parameter.name) {
                Some(found) => {
                    imported.push(found);
                    false
                }
                None => true,
            },
        );
        parameters::finish(&mut own, said, written)?;
        let parameters = [own, imported].concat();
        let constants = parameters::needed_to_build(&alone);
        let loaded: Vec<_> = parameters
            .iter()
            .filter(|parameter| !constants.contains(wgsl_name(&parameter.name).as_str()))
            .cloned()
            .collect();
        let loading = parameters::loading(&source, &loaded);
        let object: Vec<_> = (modules.plain().into_iter())
            .map(|(name, source)| {
                let source = parameters::with_variables(&source, Some(&name), &loaded);
                (name, source)
            })
            .collect();
        let shader =
            shaders::compile_with(&format!("{loading}\n{HOST_ENTRY}"), &[], &object).compiled?;
        Ok(Self {
            loading: loading.into(),
            object: object.into(),
            modules: attempt.modules.into(),
            shader: Arc::new(shader),
            forms: written::forms(written, &modules, &parameters, &loaded).0,
            wording: written::wording(written, &modules),
            parameters,
            loaded,
            uses,
        })
    }

    /// Compiles `source` quickly, with `modules` to import from, if it only differs from this script in the
    /// numbers of its parameters. Those of the modules that it uses count too. Nothing has to be
    /// built again, so the model can change while the user drags a value.
    ///
    /// This returns `None` if anything else differs, if a number is not allowed, or if a changed
    /// number is one that WGSL needs as a constant. Use [`Self::compile_with`] then.
    pub fn with_numbers_of(&self, source: &str, modules: &Modules) -> Option<Self> {
        // The same text uses the same modules, and any other text is refused below.
        let modules = modules.used(&self.modules);
        modules.check().ok()?;
        let (forms, numbers) = written::forms(source, &modules, &self.parameters, &self.loaded);
        if forms != self.forms {
            return None;
        }
        let mut script = self.clone();
        for parameter in script.parameters.iter_mut().chain(&mut script.loaded) {
            if let Some(&(_, number)) = numbers.iter().find(|(name, _)| *name == parameter.name) {
                parameter.check(number).ok()?;
                parameter.default = Some(parameter.ty.told(number));
            }
        }
        Some(script)
    }

    /// A number that stands for the script's text without the values of its parameters. Two scripts
    /// with the same number do the same thing with other values.
    pub fn wording(&self) -> u64 {
        self.wording
    }

    /// Whether what was built for this script can also run `other`. Values that are built in as
    /// constants can still differ: see [`ScriptValues::share_pipelines`].
    pub fn shares_programs(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.shader, &other.shader)
    }

    /// Whether the script uses the field before it, through `d` or `sample_sdf`. If it only makes a
    /// shape of its own, the steps before it make no difference.
    pub fn reads_input(&self) -> bool {
        self.uses.input
    }

    /// Whether the script reads its input at other points than the one it runs at.
    pub(crate) fn reads_elsewhere(&self) -> bool {
        self.uses.elsewhere
    }

    /// Whether the script reads its input at other points, and never uses `d`, the distance at the
    /// point itself.
    pub(crate) fn only_reads_elsewhere(&self) -> bool {
        self.uses.elsewhere && !self.uses.distance
    }

    /// The script with the entry point that runs it at a list of points, compiled. If it
    /// [only reads elsewhere](Self::only_reads_elsewhere), the entry point does not need `d`.
    pub(crate) fn at_points(&self) -> Result<Compiled, ShaderError> {
        let before = match self.only_reads_elsewhere() {
            true => "var held = true; return distill::script_input::read_input(p, &held);",
            false => "return d;",
        };
        let source = format!(
            "{}\n{POINTS_ENTRY}\nfn distill_before(p: vec3<f32>, d: f32) -> f32 {{ {before} }}",
            self.loading
        );
        shaders::compile_with(&source, &[shaders::ASKED_INPUT], &self.object).compiled
    }

    #[cfg(test)]
    pub(crate) fn loaded(&self) -> &[Parameter] {
        &self.loaded
    }

    /// The parameters that the script declares, in the order that they are written.
    pub fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }

    /// The names of the modules that the script uses, itself or through other modules.
    pub fn modules(&self) -> &BTreeSet<String> {
        &self.modules
    }

    /// The parameters that the script uses of `module`, by their names in that module.
    pub fn parameters_of(&self, module: &str) -> impl Iterator<Item = &str> {
        let parameters = self.parameters.iter();
        parameters.filter_map(move |parameter| name_in(module, &parameter.name))
    }

    /// Checks the values in `given`, each with its parameter's name, and returns them ready for a
    /// step. Parameters that are left out get their defaults.
    ///
    /// This fails if a name is not a parameter of the script, if a value does not suit its
    /// parameter's type, or if a parameter without a default is left out. It is for a model that
    /// has no size: a unit of the model counts as a millimetre.
    pub fn values(&self, given: &[(&str, f64)]) -> Result<ScriptValues, ScriptError> {
        self.values_on(None, given)
    }

    /// Does the same as [`Self::values`], for a model whose units are `model_unit` long. Each value
    /// is in its parameter's own unit, such as millimetres.
    pub fn values_on(
        &self,
        model_unit: Option<ModelUnit>,
        given: &[(&str, f64)],
    ) -> Result<ScriptValues, ScriptError> {
        parameters::check(&self.parameters, given)?;
        let uses_lengths = self.uses.lengths;
        Ok(ScriptValues::new(
            &self.parameters,
            &self.loaded,
            given,
            uses_lengths,
            model_unit,
        ))
    }
}

/// What the `sdf` of a script uses, itself or in the functions that it calls.
#[derive(Clone, Copy, Debug)]
struct Uses {
    /// Whether it reads its input: see [`Script::reads_input`].
    input: bool,
    /// Whether it uses `d`, the distance at the point itself.
    distance: bool,
    /// Whether it reads its input at points of its own choice.
    elsewhere: bool,
    /// Whether it uses lengths in real units, such as `mm`.
    lengths: bool,
}

impl Uses {
    /// What the `sdf` of the script `module` uses. It reads its input if it uses `d`, or if it
    /// reads any storage buffer or texture, as only the input field has those. If this cannot be
    /// determined, it is taken to use everything.
    fn of(module: &Module) -> Self {
        let everything = Self {
            input: true,
            distance: true,
            elsewhere: true,
            lengths: true,
        };
        let Some((handle, function)) = entry(module) else {
            return everything;
        };
        let Ok(info) = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::default(),
        )
        .validate(module) else {
            return everything;
        };
        // This includes what is used by the functions that it calls.
        let info = &info[handle];
        let reads_d = function.expressions.iter().any(|(expression, kind)| {
            matches!(kind, Expression::FunctionArgument(1)) && info[expression].ref_count > 0
        });
        let used: Vec<_> = module
            .global_variables
            .iter()
            .filter(|(global, _)| !info[*global].is_empty())
            .map(|(_, variable)| variable)
            .collect();
        let reads_field = used.iter().any(|variable| {
            matches!(
                variable.space,
                naga::AddressSpace::Storage { .. } | naga::AddressSpace::Handle
            )
        });
        Self {
            input: reads_d || reads_field,
            distance: reads_d,
            elsewhere: reads_field,
            lengths: (used.iter()).any(|variable| variable.binding == Some(MODEL_UNIT)),
        }
    }
}

/// The `sdf` of a script.
fn entry(module: &Module) -> Option<(Handle<Function>, &Function)> {
    (module.functions.iter()).find(|(_, function)| function.name.as_deref() == Some(ENTRY_FUNCTION))
}

/// Checks that the script's `sdf` takes a point and a distance, and returns a distance.
fn check_entry(module: &Module) -> Result<(), ScriptError> {
    let Some((_, function)) = entry(module) else {
        return Err(ScriptError::MissingEntry(None));
    };

    let is = |ty, size: Option<naga::VectorSize>| match module.types[ty].inner {
        TypeInner::Scalar(s) => size.is_none() && s.kind == ScalarKind::Float && s.width == 4,
        TypeInner::Vector { size: v, scalar } => {
            Some(v) == size && scalar.kind == ScalarKind::Float && scalar.width == 4
        }
        _ => false,
    };
    let fits = function.arguments.len() == 2
        && is(function.arguments[0].ty, Some(naga::VectorSize::Tri))
        && is(function.arguments[1].ty, None)
        && function.result.as_ref().is_some_and(|r| is(r.ty, None));
    if fits {
        return Ok(());
    }

    let type_name = |ty| wgsl_type_name(module, ty);
    let arguments: Vec<_> = function.arguments.iter().map(|a| type_name(a.ty)).collect();
    let result = function
        .result
        .as_ref()
        .map(|r| format!(" -> {}", type_name(r.ty)))
        .unwrap_or_default();
    Err(ScriptError::MissingEntry(Some(format!(
        "fn {ENTRY_FUNCTION}({}){result}",
        arguments.join(", ")
    ))))
}

/// The name of `ty` in WGSL, for use in messages.
pub(crate) fn wgsl_type_name(module: &Module, ty: naga::Handle<naga::Type>) -> String {
    let scalar = |s: naga::Scalar| match (s.kind, s.width) {
        (ScalarKind::Bool, _) => "bool".to_string(),
        (ScalarKind::Float, width) => format!("f{}", width * 8),
        (ScalarKind::Sint, width) => format!("i{}", width * 8),
        (ScalarKind::Uint, width) => format!("u{}", width * 8),
        (kind, _) => format!("{kind:?}").to_lowercase(),
    };
    let ty = &module.types[ty];
    match ty.inner {
        TypeInner::Scalar(s) => scalar(s),
        TypeInner::Vector { size, scalar: s } => format!("vec{}<{}>", size as u8, scalar(s)),
        TypeInner::Matrix {
            columns,
            rows,
            scalar: s,
        } => format!("mat{}x{}<{}>", columns as u8, rows as u8, scalar(s)),
        _ => ty
            .name
            .clone()
            .unwrap_or_else(|| "another type".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use distill_core::LengthUnit;

    use super::*;

    fn compile(source: &str) -> Result<Script, ScriptError> {
        Script::compile(source)
    }

    /// A script reads its input if it uses `d` or samples the field. A script that only makes
    /// its own shape does not, even if it reads the grid.
    #[test]
    fn a_script_reads_its_input_only_if_it_uses_it() {
        let reads = |source: &str| {
            compile(source)
                .unwrap_or_else(|e| panic!("{e}"))
                .reads_input()
        };
        assert!(reads(
            "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.1; }"
        ));
        assert!(reads(
            "import distill::script::sample_sdf;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return sample_sdf(p + vec3<f32>(0.1)); }"
        ));
        assert!(!reads(
            "fn sdf(p: vec3<f32>, d: f32) -> f32 { return length(p) - 1.0; }"
        ));
        assert!(!reads(
            "import distill::script::voxel_size;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return length(p) - voxel_size(); }"
        ));
        // Here, only a function that `sdf` calls reads it.
        assert!(reads(
            "fn grow(d: f32) -> f32 { return d - 0.1; }
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return grow(d); }"
        ));
    }

    /// A model runs its steps again when its size changes, but only if a script uses a length in a
    /// real unit, as a value or by itself.
    #[test]
    fn only_lengths_in_real_units_depend_on_the_models_size() {
        let changes = |unit: &str, amount: &str| {
            let script = compile(&format!(
                "import distill::script::{{inches, mm, voxel_size}};
                 @unit({unit}) override a: f32 = 2.0;
                 fn unused() -> f32 {{ return mm(1.0); }}
                 fn wall() -> f32 {{ return inches(1.0); }}
                 fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return d - a - {amount}; }}"
            ))
            .unwrap_or_else(|e| panic!("{e}"));
            let unit = ModelUnit::new(3.0, LengthUnit::Centimetres).ok();
            script.values(&[]).unwrap() != script.values_on(unit, &[]).unwrap()
        };
        for (unit, amount) in [("model", "mm(2.0)"), ("model", "wall()"), ("in", "2.0")] {
            assert!(changes(unit, amount), "{unit} {amount}");
        }
        for amount in ["2.0", "voxel_size()"] {
            assert!(!changes("model", amount), "{amount}");
        }
    }

    #[test]
    fn a_script_compiles_with_the_library() {
        compile(
            "import distill::script::sample_sdf;
             import distill::sdf::{sphere, op_smooth_union};
             import distill::noise::fbm;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 let s = sphere(p - vec3<f32>(1.0, 0.0, 0.0), 0.5);
                 return op_smooth_union(sample_sdf(p), s, 0.1) + 0.01 * fbm(p * 4.0, 3u);
             }",
        )
        .unwrap_or_else(|e| panic!("{e}"));
    }

    #[test]
    fn a_script_without_sdf_is_refused() {
        let error = compile("fn shape(p: vec3<f32>) -> f32 { return 0.0; }").unwrap_err();
        assert!(matches!(error, ScriptError::MissingEntry(None)), "{error}");
    }

    #[test]
    fn a_misshapen_sdf_is_refused_with_what_was_found() {
        let error = compile("fn sdf(p: vec3<f32>) -> f32 { return 0.0; }").unwrap_err();
        let message = error.to_string();
        assert!(
            matches!(error, ScriptError::MissingEntry(Some(_))),
            "{message}"
        );
        assert!(
            message.contains("found `fn sdf(vec3<f32>) -> f32`"),
            "{message}"
        );
    }

    /// The line, column and message of the error in `source`, which must not compile.
    fn error_at(source: &str) -> (u32, u32, String) {
        let error = compile(source).unwrap_err();
        let location = error
            .location()
            .unwrap_or_else(|| panic!("no location for: {error}"));
        (location.line, location.column, error.to_string())
    }

    /// Comments and blank lines, which `wesl` leaves out of the WGSL that it gives to naga.
    const PREAMBLE: &str = "// An offset.\n// Second line.\n\nimport distill::sdf::sphere;\n\n\
                            /// Doubles.\nfn twice(x: f32) -> f32 {\n    // inside\n    \
                            return x * 2.0;\n}\n\n\n";

    #[test]
    fn a_syntax_error_is_placed_in_the_script() {
        let (line, column, message) =
            error_at("fn sdf(p: vec3<f32>, d: f32) -> f32 {\n    return d +;\n}");
        assert_eq!((line, column), (2, 15), "{message}");
        assert_eq!(message, "2:15: unexpected token `;`");
    }

    #[test]
    fn an_unknown_name_is_placed_past_comments_and_blank_lines() {
        let source = format!(
            "{PREAMBLE}fn sdf(p: vec3<f32>, d: f32) -> f32 {{\n    // comment\n    \
             let r = sphere(p, 1.0);\n    return d - nope;\n}}"
        );
        let (line, column, message) = error_at(&source);
        assert_eq!((line, column), (16, 16), "{message}");
        assert!(message.contains("`nope`"), "{message}");
    }

    #[test]
    fn a_type_error_is_placed_in_the_script() {
        let source =
            format!("{PREAMBLE}fn sdf(p: vec3<f32>, d: f32) -> f32 {{\n\n    return twice(p);\n}}");
        let (line, _, message) = error_at(&source);
        assert_eq!(line, 15, "{message}");
    }

    #[test]
    fn a_bad_library_call_is_placed_at_the_call() {
        let source = format!(
            "{PREAMBLE}fn sdf(p: vec3<f32>, d: f32) -> f32 {{\n    // one argument short\n    \
             return sphere(p);\n}}"
        );
        let (line, _, message) = error_at(&source);
        assert_eq!(line, 15, "{message}");
    }
}
