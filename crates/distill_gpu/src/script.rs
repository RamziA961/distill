//! Compiles and checks the scripts that users write. This runs on the CPU, so a script can be
//! checked on every edit, without a GPU. The `step` module then runs it on the GPU.

use std::sync::Arc;

use distill_core::ModelUnit;
use naga::{Block, Expression, Function, Handle, Module, ScalarKind, Statement, TypeInner};

use crate::{
    attributes,
    parameters::{self, Parameter, ParameterType, ScriptValues},
    shaders::{self, Compiled, ShaderError},
    written::{self, Form},
};

/// The name of the function that every script must have.
pub const ENTRY_FUNCTION: &str = "sdf";

/// The code that runs a script's `sdf`. It is added after the script and the code that loads its
/// values, not before, so that errors in the script keep their own line numbers.
const HOST_ENTRY: &str = include_str!("shaders/script_entry.wesl");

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
    /// The GPU refused the step. The earlier checks should have caught any mistake in the script
    /// or its values, so this is a bug in distill or in the driver.
    #[error("the GPU refused the script: {0}")]
    Pipeline(String),
}

impl ScriptError {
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
    /// What the user wrote, without distill's own attributes. The numbers in it may be out of date:
    /// see [`Self::with_numbers_of`].
    source: Arc<str>,
    /// The compiled script, including the entry points that run it.
    pub(crate) shader: Arc<Compiled>,
    form: Form,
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
        // Compile the script on its own first. A missing or wrong `sdf` is then reported as
        // such, and not as an error in the entry point that is added later.
        let written = source;
        let (source, said) = attributes::take(source)?;
        let alone = shaders::compile_source(&source)?.module;
        check_entry(&alone)?;
        let uses = Uses::of(&alone);

        // The library modules have no overrides, so all of these belong to the script.
        let mut parameters = parameters::declared(&alone)?;
        attributes::describe(&mut parameters, said)?;
        for (name, formula) in written::formulas(written) {
            if let Some(parameter) = parameters.iter_mut().find(|p| p.name == name) {
                parameter.formula = Some(formula);
            }
        }
        if let Some(parameter) =
            (parameters.iter()).find(|p| p.unit.is_some() && p.formula.is_some())
        {
            return Err(ScriptError::UnitOfFormula(parameter.name.clone()));
        }
        let constants = parameters::needed_to_build(&alone);
        let loaded: Vec<_> = parameters
            .iter()
            .filter(|parameter| !constants.contains(parameter.name.as_str()))
            .cloned()
            .collect();
        let loading = parameters::loading(&source, &loaded);
        let shader = shaders::compile_source(&format!("{loading}\n{HOST_ENTRY}"))?;
        Ok(Self {
            source: source.into(),
            shader: Arc::new(shader),
            form: Form::of(written, &loaded).0,
            wording: written::wording(written),
            parameters,
            loaded,
            uses,
        })
    }

    /// Compiles `source` quickly, if it only differs from this script in the numbers of its
    /// parameters. Nothing has to be built again, so the model can change while the user drags a
    /// value.
    ///
    /// This returns `None` if anything else differs, if a number is not allowed, or if a changed
    /// number is one that WGSL needs as a constant. Use [`Self::compile`] then.
    pub fn with_numbers_of(&self, source: &str) -> Option<Self> {
        let (form, numbers) = Form::of(source, &self.loaded);
        if form != self.form {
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

    /// Whether the script uses `d`, the distance that the steps before it left.
    pub(crate) fn uses_distance(&self) -> bool {
        self.uses.distance
    }

    /// In how many places the script reads its input for one point, each round of a loop included.
    /// All branches count, although only one of them runs.
    pub(crate) fn input_reads(&self) -> u32 {
        let module = &self.shader.module;
        let (_, sdf) = entry(module).expect("the script compiled");
        let read = shaders::compiled_name("script_input", "read_input");
        u32::from(self.uses_distance()).saturating_add(calls(module, &sdf.body, &read))
    }

    /// The script with `values` built into it. It has no parameters any more, and no entry points.
    pub(crate) fn with_values(&self, values: &ScriptValues) -> String {
        parameters::built_in(&self.source, self.parameters(), &self.loaded, values)
    }

    #[cfg(test)]
    pub(crate) fn loaded(&self) -> &[Parameter] {
        &self.loaded
    }

    /// The parameters that the script declares, in the order that they are written.
    pub fn parameters(&self) -> &[Parameter] {
        &self.parameters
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
            lengths: (used.iter()).any(|variable| variable.binding == Some(MODEL_UNIT)),
        }
    }
}

/// The `sdf` of a script.
fn entry(module: &Module) -> Option<(Handle<Function>, &Function)> {
    (module.functions.iter()).find(|(_, function)| function.name.as_deref() == Some(ENTRY_FUNCTION))
}

/// How often a call in a loop is counted, as the number of rounds is not known.
const LOOP_ROUNDS: u32 = 16;

/// In how many places `block` calls the function `name`, itself or in the functions that it calls.
/// The compiler copies a function to every place that calls it, so all branches count.
fn calls(module: &Module, block: &Block, name: &str) -> u32 {
    let inside = |block: &Block| calls(module, block, name);
    (block.iter())
        .map(|statement| match statement {
            Statement::Block(block) => inside(block),
            Statement::If { accept, reject, .. } => inside(accept).saturating_add(inside(reject)),
            Statement::Switch { cases, .. } => {
                let cases = cases.iter().map(|case| inside(&case.body));
                cases.fold(0, u32::saturating_add)
            }
            Statement::Loop {
                body, continuing, ..
            } => LOOP_ROUNDS.saturating_mul(inside(body).saturating_add(inside(continuing))),
            Statement::Call { function, .. } => {
                let function = &module.functions[*function];
                if function.name.as_deref() == Some(name) {
                    1
                } else {
                    inside(&function.body)
                }
            }
            _ => 0,
        })
        .fold(0, u32::saturating_add)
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
