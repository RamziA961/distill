//! User scripts: a WESL function run at the points of a sparse field, reading one field
//! and writing another.
//!
//! A script defines
//!
//! ```wgsl
//! fn sdf(p: vec3<f32>, d: f32) -> f32
//! ```
//!
//! returning the new field at `p` (a voxel centre, in model units) given the input field
//! `d` there. It may import `distill::script` for `sample_sdf` and the grid, and
//! `distill::sdf` and `distill::noise` for primitives, combinators and noise. Its parameters
//! are WGSL `override` declarations, set by name when the step is built.

use naga::{Expression, Literal, Module, ScalarKind, TypeInner};
use wgpu::util::DeviceExt;

use crate::{
    SparseSdf,
    shaders::{self, ShaderError},
    sparse,
    sparse::Band,
    voxelize::SDF_FORMAT,
};

/// The function every script defines.
pub const ENTRY_FUNCTION: &str = "sdf";

/// The parameter a script declares to say how far, in model units, it can move the surface
/// outward: `override reach: f32 = amount;`. Its input holds exact values that far outside
/// its surface, and the grid leaves at least that much room around the mesh.
pub const REACH_PARAMETER: &str = "reach";

/// The parameter a script declares to say how far, in model units, it can make surface
/// inside its input's: `override depth: f32 = thickness;`. Its input holds exact values
/// that far inside its surface.
pub const DEPTH_PARAMETER: &str = "depth";

/// Must match `@workgroup_size` of `distill_script_corners` in [`HOST_ENTRY`] and of
/// `choose` in `step.wesl`.
const WORKGROUP_SIZE: u32 = 4;

/// Appended to every script: runs its `sdf` at every corner of the grid's cells, then at
/// every voxel of the bricks `step.wesl` gives out, or at every corner for a rough look.
/// Appended rather than prepended so errors in the script keep its own line numbers.
///
/// At a voxel of a brick within the output's band, where the script read values outside
/// its input's bricks, it runs again with each nudged on its own by as much as
/// interpolating it can be off, up and down, then all together: those that move its result
/// should have been held, and the step notes how far out they lay. A rough look does the
/// same with every value it reads, and notes how far from its input's surface the step
/// read where it matters.
const HOST_ENTRY: &str = "

@compute @workgroup_size(4, 4, 4)
fn distill_script_corners(@builtin(global_invocation_id) corner: vec3<u32>) {
    if (!distill::script::is_corner(corner)) {
        return;
    }
    let id = distill::script::corner_voxel(corner);
    let d = distill::script::input(id);
    distill::script::write_corner(corner, sdf(distill::script::voxel_center(id), d), d);
}

// Runs `sdf` at `p`, voxel `id`'s centre, where it gave `value`, with each value it read
// outside its input's bricks nudged in turn, then all together, and marks those that move
// it: see `script.wesl`. Whether any did.
fn distill_mark_reads(p: vec3<f32>, id: vec3<u32>, value: f32) -> bool {
    let noted = distill::script::reads_noted();
    var any = false;
    for (var index = 0u; index < noted; index++) {
        distill::script::nudge_one(index, true);
        var moved = distill::script::moved(value, sdf(p, distill::script::input_read(id)));
        distill::script::nudge_one(index, false);
        moved = moved || distill::script::moved(value, sdf(p, distill::script::input_read(id)));
        if (moved) {
            distill::script::mark_read(index);
            any = true;
        }
    }
    if (!any) {
        distill::script::nudge_all(true);
        var moved = distill::script::moved(value, sdf(p, distill::script::input_read(id)));
        distill::script::nudge_all(false);
        moved = moved || distill::script::moved(value, sdf(p, distill::script::input_read(id)));
        if (moved) {
            distill::script::mark_all_reads();
            any = true;
        }
    }
    return any;
}

@compute @workgroup_size(9, 9, 1)
fn distill_script_bricks(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    let slot = distill::script::brick_slot(group);
    if (!distill::script::is_brick(slot)) {
        return;
    }
    for (var z = 0u; z < 9u; z++) {
        let texel = vec3<u32>(local.xy, z);
        let id = distill::script::brick_voxel(slot, texel);
        let p = distill::script::voxel_center(id);
        distill::script::begin_reads(false);
        let value = sdf(p, distill::script::input_read(id));
        if (distill::script::reads_to_check(value) && distill_mark_reads(p, id, value)) {
            distill::script::note_run_reads();
        }
        distill::script::write_brick(slot, texel, value, distill::script::input(id));
    }
}

@compute @workgroup_size(4, 4, 4)
fn distill_script_look(@builtin(global_invocation_id) corner: vec3<u32>) {
    if (!distill::script::is_corner(corner)) {
        return;
    }
    let id = distill::script::corner_voxel(corner);
    let p = distill::script::voxel_center(id);
    distill::script::begin_reads(true);
    let value = sdf(p, distill::script::input_read(id));
    if (distill_mark_reads(p, id, value)) {
        distill::script::note_look_reads(value);
    }
    distill::script::write_corner(corner, value, distill::script::input(id));
}
";

/// Why a script cannot run.
#[derive(Clone, Debug, thiserror::Error)]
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
    #[error("parameter `{0}` has an `@id`; scripts set parameters by name, so leave the `@id` out")]
    ParameterId(String),
    #[error("parameter `{name}` is {ty}; parameters must be f32, i32, u32 or bool")]
    UnsupportedParameter { name: String, ty: String },
    #[error(
        "`override {0}` must be an f32 worked out from numbers and the script's other \
         parameters, with + - * /, abs, min, max and clamp"
    )]
    Declared(&'static str),
    /// The GPU refused the step. Checks before it should have caught any mistake in the
    /// script or its values, so this is a bug in distill or the driver.
    #[error("the GPU refused the script: {0}")]
    Pipeline(String),
}

/// The type of a script parameter, which decides the values it takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParameterType {
    F32,
    I32,
    U32,
    Bool,
}

impl ParameterType {
    /// Whether `value` can be given for a parameter of this type: integers must be whole and
    /// in range, booleans 0 or 1, and floats finite in f32.
    pub fn accepts(self, value: f64) -> bool {
        match self {
            Self::F32 => (value as f32).is_finite(),
            Self::I32 => {
                value.fract() == 0.0 && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&value)
            }
            Self::U32 => value.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&value),
            Self::Bool => value == 0.0 || value == 1.0,
        }
    }
}

impl std::fmt::Display for ParameterType {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Self::F32 => "f32",
            Self::I32 => "i32",
            Self::U32 => "u32",
            Self::Bool => "bool",
        })
    }
}

impl ScriptError {
    /// Where in the script the error is, for compile errors in the script's own code.
    pub fn location(&self) -> Option<crate::SourceLocation> {
        match self {
            Self::Shader(error) => error.location,
            _ => None,
        }
    }
}

/// A script parameter: an `override` declaration in the script.
#[derive(Clone, Debug, PartialEq)]
pub struct Parameter {
    pub name: String,
    pub ty: ParameterType,
    /// The value it takes when none is given, if it has one written as a plain number.
    pub default: Option<f64>,
    /// Whether it has no default, so a value must be given.
    pub required: bool,
}

/// A script that compiled and validated, ready to build steps from.
#[derive(Clone, Debug)]
pub struct Script {
    module: Module,
    parameters: Vec<Parameter>,
    /// Whether its `sdf` reads its input: `d`, or the input field through `sample_sdf`.
    reads_input: bool,
}

impl Script {
    /// Compiles and validates `source`. Nothing runs on the GPU, so this is cheap enough to
    /// do on every edit.
    ///
    /// Errors in the script's own code carry their line and column in `source`
    /// ([`ScriptError::location`]). Known limit: naga places some type errors only at an
    /// expression's origin, so a `return` of the wrong type points at the parameter it
    /// returns rather than at the `return`.
    pub fn compile(source: &str) -> Result<Self, ScriptError> {
        // Compile the script alone first, so a missing or misshapen `sdf` is reported as
        // such rather than as an error in the host's entry point.
        let alone = shaders::compile_source(source)?;
        check_entry(&alone)?;
        let reads_input = reads_input(&alone);

        let module = shaders::compile_source(&format!("{source}{HOST_ENTRY}"))?;
        let parameters = parameters(&module)?;
        let script = Self {
            module,
            parameters,
            reads_input,
        };
        // Worked out from the defaults, with a value of 0 for parameters that have none,
        // to refuse a reach or depth that cannot be worked out on the CPU.
        for name in [REACH_PARAMETER, DEPTH_PARAMETER] {
            if script
                .declared(name, &[])
                .is_some_and(|value| value.is_err())
            {
                return Err(ScriptError::Declared(name));
            }
        }
        Ok(script)
    }

    /// How far, in model units, the script says it can move the surface outward with
    /// `values` for its parameters, from its [`REACH_PARAMETER`]: `None` if it declares
    /// none. A reach below zero, or not a number, is zero.
    pub fn reach(&self, values: &[(&str, f64)]) -> Option<Result<f64, ScriptError>> {
        self.declared(REACH_PARAMETER, values)
    }

    /// How far, in model units, the script says it can make surface inside its input's
    /// with `values` for its parameters, from its [`DEPTH_PARAMETER`]: `None` if it
    /// declares none. A depth below zero, or not a number, is zero.
    pub fn depth(&self, values: &[(&str, f64)]) -> Option<Result<f64, ScriptError>> {
        self.declared(DEPTH_PARAMETER, values)
    }

    /// Whether its `sdf` reads its input, `d` or the field through `sample_sdf`: a script
    /// that makes a shape of its own asks nothing of the field before it.
    pub fn reads_input(&self) -> bool {
        self.reads_input
    }

    /// The value of the override `name`, worked out with `values` for the parameters,
    /// at least zero: `None` if it declares none.
    fn declared(
        &self,
        name: &'static str,
        values: &[(&str, f64)],
    ) -> Option<Result<f64, ScriptError>> {
        let (_, declared) = self
            .module
            .overrides
            .iter()
            .find(|(_, o)| o.name.as_deref() == Some(name))?;
        let is_f32 = matches!(
            self.module.types[declared.ty].inner,
            TypeInner::Scalar(naga::Scalar::F32)
        );
        let given = values
            .iter()
            .find(|(given, _)| *given == name)
            .map(|&(_, value)| value);
        let value = match (is_f32, given, declared.init) {
            (false, _, _) => None,
            (true, Some(value), _) => Some(value),
            (true, None, Some(init)) => evaluate(&self.module, init, values),
            (true, None, None) => Some(0.0),
        };
        Some(
            value
                .map(|value| if value > 0.0 { value } else { 0.0 })
                .ok_or(ScriptError::Declared(name)),
        )
    }

    pub fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }

    /// Checks that `values` name only this script's parameters, suit their types and cover
    /// those without a default.
    pub fn check_values(&self, values: &[(&str, f64)]) -> Result<(), ScriptError> {
        for &(name, value) in values {
            let Some(parameter) = self.parameters.iter().find(|p| p.name == name) else {
                return Err(ScriptError::UnknownParameter(name.to_string()));
            };
            if !parameter.ty.accepts(value) {
                return Err(ScriptError::InvalidValue {
                    name: name.to_string(),
                    ty: parameter.ty,
                    value,
                });
            }
        }
        match self
            .parameters
            .iter()
            .find(|p| p.required && !values.iter().any(|(name, _)| *name == p.name))
        {
            Some(missing) => Err(ScriptError::MissingParameter(missing.name.clone())),
            None => Ok(()),
        }
    }
}

/// Whether the `sdf` of `module`, a script alone, reads its input: uses its `d`, or reads
/// a storage buffer or texture, which only the input field's bindings are. Yes if that
/// cannot be told.
fn reads_input(module: &Module) -> bool {
    let Some((handle, function)) = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some(ENTRY_FUNCTION))
    else {
        return true;
    };
    let Ok(info) = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    )
    .validate(module) else {
        return true;
    };
    // Its uses include those of the functions it calls.
    let info = &info[handle];
    let reads_d = function.expressions.iter().any(|(expression, kind)| {
        matches!(kind, Expression::FunctionArgument(1)) && info[expression].ref_count > 0
    });
    let reads_field = module.global_variables.iter().any(|(global, variable)| {
        let field = matches!(
            variable.space,
            naga::AddressSpace::Storage { .. } | naga::AddressSpace::Handle
        );
        field && !info[global].is_empty()
    });
    reads_d || reads_field
}

/// Checks that the script's `sdf` takes a point and a distance and returns a distance.
fn check_entry(module: &Module) -> Result<(), ScriptError> {
    let Some((_, function)) = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some(ENTRY_FUNCTION))
    else {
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

/// How `ty` is written in WGSL, for messages.
fn wgsl_type_name(module: &Module, ty: naga::Handle<naga::Type>) -> String {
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

/// The script's `override` declarations. The library modules declare none, so every
/// override in the compiled module is the script's own.
fn parameters(module: &Module) -> Result<Vec<Parameter>, ScriptError> {
    module
        .overrides
        .iter()
        .filter_map(|(_, o)| Some((o.name.clone()?, o)))
        .map(|(name, o)| {
            if o.id.is_some() {
                return Err(ScriptError::ParameterId(name));
            }
            let ty = match module.types[o.ty].inner {
                TypeInner::Scalar(s) => match (s.kind, s.width) {
                    (ScalarKind::Float, 4) => Some(ParameterType::F32),
                    (ScalarKind::Sint, 4) => Some(ParameterType::I32),
                    (ScalarKind::Uint, 4) => Some(ParameterType::U32),
                    (ScalarKind::Bool, _) => Some(ParameterType::Bool),
                    _ => None,
                },
                _ => None,
            };
            let Some(ty) = ty else {
                return Err(ScriptError::UnsupportedParameter {
                    name,
                    ty: wgsl_type_name(module, o.ty),
                });
            };
            let default = o
                .init
                .and_then(|init| match module.global_expressions[init] {
                    Expression::Literal(literal) => literal_value(literal),
                    _ => None,
                });
            Ok(Parameter {
                name,
                ty,
                default,
                required: o.init.is_none(),
            })
        })
        .collect()
}

/// The value of `expression`, an override's initializer, with `values` for the script's
/// parameters and their defaults otherwise; a parameter with neither is 0. `None` if it
/// uses anything but numbers, parameters, arithmetic, `abs`, `min`, `max` and `clamp`.
fn evaluate(
    module: &Module,
    expression: naga::Handle<Expression>,
    values: &[(&str, f64)],
) -> Option<f64> {
    use naga::{BinaryOperator as B, MathFunction as M, UnaryOperator as U};
    let eval = |expression| evaluate(module, expression, values);
    Some(match module.global_expressions[expression] {
        Expression::Literal(literal) => literal_value(literal)?,
        Expression::ZeroValue(_) => 0.0,
        Expression::Constant(constant) => eval(module.constants[constant].init)?,
        Expression::Override(handle) => {
            let o = &module.overrides[handle];
            let given = values
                .iter()
                .find(|(name, _)| o.name.as_deref() == Some(*name))
                .map(|&(_, value)| value);
            match (given, o.init) {
                (Some(value), _) => value,
                (None, Some(init)) => eval(init)?,
                (None, None) => 0.0,
            }
        }
        Expression::As { expr, .. } => eval(expr)?,
        Expression::Unary {
            op: U::Negate,
            expr,
        } => -eval(expr)?,
        Expression::Binary { op, left, right } => {
            let (left, right) = (eval(left)?, eval(right)?);
            match op {
                B::Add => left + right,
                B::Subtract => left - right,
                B::Multiply => left * right,
                B::Divide => left / right,
                _ => return None,
            }
        }
        Expression::Math {
            fun,
            arg,
            arg1,
            arg2,
            ..
        } => match (fun, arg1, arg2) {
            (M::Abs, None, None) => eval(arg)?.abs(),
            (M::Min, Some(b), None) => eval(arg)?.min(eval(b)?),
            (M::Max, Some(b), None) => eval(arg)?.max(eval(b)?),
            // As WGSL's clamp, which takes `high` should `low` be above it.
            (M::Clamp, Some(low), Some(high)) => eval(arg)?.max(eval(low)?).min(eval(high)?),
            _ => return None,
        },
        _ => return None,
    })
}

fn literal_value(literal: Literal) -> Option<f64> {
    Some(match literal {
        Literal::F64(v) => v,
        Literal::F32(v) => v.into(),
        Literal::U32(v) => v.into(),
        Literal::I32(v) => v.into(),
        Literal::Bool(v) => f64::from(u8::from(v)),
        Literal::AbstractFloat(v) => v,
        Literal::AbstractInt(v) => v as f64,
        _ => return None,
    })
}

/// A script built for the GPU with its parameter values, ready to run on any grid by a
/// [`StepRunner`].
pub struct ScriptStep {
    corners: wgpu::ComputePipeline,
    bricks: wgpu::ComputePipeline,
}

impl ScriptStep {
    /// Builds `script` with `values` for its parameters, for `runner`. Parameters left out
    /// take their defaults.
    pub fn new(
        device: &wgpu::Device,
        runner: &StepRunner,
        script: &Script,
        values: &[(&str, f64)],
    ) -> Result<Self, ScriptError> {
        let [corners, bricks] = build(
            device,
            runner,
            script,
            values,
            ["distill_script_corners", "distill_script_bricks"],
        )?;
        Ok(Self { corners, bricks })
    }
}

/// A script built for the GPU with its parameter values to take a rough look at what it
/// makes, at cells' corners alone, noting how far from its input's surface it reads: see
/// [`StepRunner::run_corners`].
pub struct LookStep(wgpu::ComputePipeline);

impl LookStep {
    /// Builds `script` with `values` for its parameters, for `runner`, as
    /// [`ScriptStep::new`] does.
    pub fn new(
        device: &wgpu::Device,
        runner: &StepRunner,
        script: &Script,
        values: &[(&str, f64)],
    ) -> Result<Self, ScriptError> {
        let [look] = build(device, runner, script, values, ["distill_script_look"])?;
        Ok(Self(look))
    }
}

/// The pipelines running `script` with `values` from each of `HOST_ENTRY`'s `entry_points`.
fn build<const N: usize>(
    device: &wgpu::Device,
    runner: &StepRunner,
    script: &Script,
    values: &[(&str, f64)],
    entry_points: [&str; N],
) -> Result<[wgpu::ComputePipeline; N], ScriptError> {
    script.check_values(values)?;
    // Only the grid's room and the bands read the reach and depth, but values they
    // cannot be worked out from are refused here as any other bad value is.
    script.reach(values).transpose()?;
    script.depth(values).transpose()?;
    // The checks above should leave nothing for wgpu to refuse, but if it does, report it
    // here rather than leave a broken pipeline to fail when it runs.
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("distill script"),
        source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(script.module.clone())),
    });
    let pipelines = entry_points.map(|entry_point| {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry_point),
            layout: Some(&runner.layout),
            module: &shader,
            entry_point: Some(entry_point),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: values,
                ..Default::default()
            },
            cache: None,
        })
    });
    if let Some(error) = futures_lite::future::block_on(scope.pop()) {
        return Err(ScriptError::Pipeline(error.to_string()));
    }
    Ok(pipelines)
}

/// Runs script steps from one sparse field into another: see `script.wesl` and
/// `step.wesl`. Steps are built for it with [`ScriptStep::new`].
pub struct StepRunner {
    read_layout: wgpu::BindGroupLayout,
    write_layout: wgpu::BindGroupLayout,
    dispatch_layout: wgpu::BindGroupLayout,
    propagate_layout: wgpu::BindGroupLayout,
    marks_layout: wgpu::BindGroupLayout,
    /// The layout of the passes that run the script, or choose bricks: the input to read,
    /// the output to write, and the output's marks and band.
    layout: wgpu::PipelineLayout,
    choose: wgpu::ComputePipeline,
    no_bricks: wgpu::ComputePipeline,
    begin_round: wgpu::ComputePipeline,
    choose_marked: wgpu::ComputePipeline,
    arguments: wgpu::ComputePipeline,
    leaks: wgpu::ComputePipeline,
    propagate: wgpu::ComputePipeline,
}

/// A compute pass in `encoder` with `groups` set, each at its index.
fn begin<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    label: &str,
    groups: &[(u32, &wgpu::BindGroup)],
) -> wgpu::ComputePass<'a> {
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some(label),
        timestamp_writes: None,
    });
    for &(index, group) in groups {
        pass.set_bind_group(index, group, &[]);
    }
    pass
}

/// Rounds of bricks a step gives to cells its surface leaked into, after the first. A
/// round with nothing to do dispatches no bricks, and costs a check of the bricks' faces.
const LEAK_ROUNDS: u32 = 6;

impl StepRunner {
    pub fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        let module = shaders::compile(shaders::STEP)?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("distill step"),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)),
        });
        let read_layout = SparseSdf::read_layout(device);
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let storage = |binding, read_only| {
            entry(
                binding,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            )
        };
        let group_layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let write_layout = group_layout(
            "distill step output",
            &[
                storage(0, false),
                storage(1, false),
                storage(2, false),
                storage(3, false),
                entry(
                    4,
                    wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: SDF_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D3,
                    },
                ),
            ],
        );
        let dispatch_layout = group_layout("distill step dispatch", &[storage(0, false)]);
        let propagate_layout = group_layout("distill step input counter", &[storage(1, true)]);
        let marks_layout = group_layout(
            "distill step marks",
            &[
                storage(0, false),
                entry(
                    1,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    2,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    3,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        );
        let pipeline_layout = |groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("distill step"),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let layout = pipeline_layout(&[
            Some(&read_layout),
            Some(&write_layout),
            None,
            Some(&marks_layout),
        ]);
        let arguments_layout =
            pipeline_layout(&[None, Some(&write_layout), Some(&dispatch_layout)]);
        let leaks_layout = pipeline_layout(&[Some(&read_layout), None, None, Some(&marks_layout)]);
        let propagate_pipeline_layout = pipeline_layout(&[
            None,
            Some(&write_layout),
            Some(&propagate_layout),
            Some(&marks_layout),
        ]);
        let pipeline = |entry_point, layout| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry_point),
                layout: Some(layout),
                module: &shader,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Ok(Self {
            choose: pipeline("choose", &layout),
            no_bricks: pipeline("no_bricks", &layout),
            begin_round: pipeline("begin_round", &layout),
            choose_marked: pipeline("choose_marked", &layout),
            arguments: pipeline("arguments", &arguments_layout),
            leaks: pipeline("leaks", &leaks_layout),
            propagate: pipeline("propagate", &propagate_pipeline_layout),
            read_layout,
            write_layout,
            dispatch_layout,
            propagate_layout,
            marks_layout,
            layout,
        })
    }

    /// Records the passes running `step` from `input`, which holds `input_band`, into
    /// `output`, two fields on the same grid: the script at every corner, the cells where
    /// the output may come within `band` given bricks, and the script at every voxel of
    /// those the pool holds; then rounds giving bricks to cells the surface leaked into,
    /// all on the GPU.
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        step: &ScriptStep,
        input: &SparseSdf,
        input_band: Band,
        output: &SparseSdf,
        band: Band,
    ) {
        let grid = input.grid();
        debug_assert_eq!(grid, output.grid(), "a step reads and writes one grid");
        let ScriptGroups { read, write, marks } =
            self.script_groups(device, input, input_band, output, band, read_error(grid));
        let read_output = output.read_group(device, &self.read_layout);
        let dispatch = bind(
            device,
            "distill step dispatch",
            &self.dispatch_layout,
            &[(0, output.dispatch().as_entire_binding())],
        );
        let counted = bind(
            device,
            "distill step input counter",
            &self.propagate_layout,
            &[(1, input.counter().as_entire_binding())],
        );
        let cells = sparse::cells(grid);
        let corners = cells + 1;
        encoder.clear_buffer(output.counter(), 0, None);
        encoder.clear_buffer(output.marks(), 0, None);
        // Each pass sets only the groups its pipelines read, so a pool written in one pass
        // can be read in a later one.
        let script_groups = [(0, &read), (1, &write), (3, &marks)];
        let bricks = |encoder: &mut wgpu::CommandEncoder| {
            let mut pass = begin(
                encoder,
                "distill step arguments",
                &[(1, &write), (2, &dispatch)],
            );
            pass.set_pipeline(&self.arguments);
            pass.dispatch_workgroups(1, 1, 1);
            drop(pass);
            // A pass of its own, as a dispatch cannot read its workgroups from a buffer
            // bound for writing.
            let mut pass = begin(encoder, "distill step bricks", &script_groups);
            pass.set_pipeline(&step.bricks);
            pass.dispatch_workgroups_indirect(output.dispatch(), 0);
            drop(pass);
            let mut pass = begin(
                encoder,
                "distill step leaks",
                &[(0, &read_output), (3, &marks)],
            );
            pass.set_pipeline(&self.leaks);
            dispatch_over(&mut pass, cells);
        };

        let mut pass = begin(encoder, "distill step", &script_groups);
        pass.set_pipeline(&step.corners);
        dispatch_over(&mut pass, corners);
        pass.set_pipeline(&self.choose);
        dispatch_over(&mut pass, cells);
        drop(pass);
        bricks(encoder);
        for _ in 0..LEAK_ROUNDS {
            let mut pass = begin(encoder, "distill step round", &script_groups);
            pass.set_pipeline(&self.begin_round);
            pass.dispatch_workgroups(1, 1, 1);
            pass.set_pipeline(&self.choose_marked);
            dispatch_over(&mut pass, cells);
            drop(pass);
            bricks(encoder);
        }
        let mut pass = begin(
            encoder,
            "distill step flags",
            &[(1, &write), (2, &counted), (3, &marks)],
        );
        pass.set_pipeline(&self.propagate);
        pass.dispatch_workgroups(1, 1, 1);
    }

    /// Records the passes running `step` from `input` into `output` at their cells'
    /// corners alone, giving no cell a brick: a rough look at what the step makes over a
    /// grid too large for bricks, from an input of corners alone, such as
    /// [`crate::Voxelizer::voxelize_corners`] gives or this gave the step before. The
    /// step reads its input through the corners, so detail finer than a cell is smoothed.
    /// How far from its input's surface it reads where that matters is left in the
    /// output's counter, for a [`crate::BrickTally`] to read back as [`crate::Reads`]: what
    /// it reads matters where nudging it by `error` moves the result, which should be
    /// [`read_error`] on the grid the step will run on, as it does there.
    pub fn run_corners(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        step: &LookStep,
        input: &SparseSdf,
        output: &SparseSdf,
        error: f32,
    ) {
        let grid = input.grid();
        debug_assert_eq!(grid, output.grid(), "a step reads and writes one grid");
        let ScriptGroups { read, write, marks } =
            self.script_groups(device, input, Band::SURFACE, output, Band::SURFACE, error);
        encoder.clear_buffer(output.counter(), 0, None);
        let mut pass = begin(
            encoder,
            "distill step corners",
            &[(0, &read), (1, &write), (3, &marks)],
        );
        pass.set_pipeline(&step.0);
        dispatch_over(&mut pass, sparse::cells(grid) + 1);
        pass.set_pipeline(&self.no_bricks);
        dispatch_over(&mut pass, sparse::cells(grid));
    }

    /// The groups the passes running a script, or choosing its bricks, bind: `input` to
    /// read, `output` to write, and the output's marks with both bands and how far to nudge
    /// values read outside the input's bricks, `error`, in model units.
    fn script_groups(
        &self,
        device: &wgpu::Device,
        input: &SparseSdf,
        input_band: Band,
        output: &SparseSdf,
        band: Band,
        error: f32,
    ) -> ScriptGroups {
        let uniform = |label, contents: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage: wgpu::BufferUsages::UNIFORM,
            })
        };
        let band = uniform("distill step band", bytemuck::bytes_of(&band));
        let input_band = uniform("distill step input band", bytemuck::bytes_of(&input_band));
        // Padded to the 16 bytes a uniform buffer may need to be.
        let error = uniform(
            "distill step read error",
            bytemuck::bytes_of(&[error, 0.0, 0.0, 0.0]),
        );
        ScriptGroups {
            read: input.read_group(device, &self.read_layout),
            write: bind(
                device,
                "distill step output",
                &self.write_layout,
                &[
                    (0, output.coarse().as_entire_binding()),
                    (1, output.table().as_entire_binding()),
                    (2, output.brick_cells().as_entire_binding()),
                    (3, output.counter().as_entire_binding()),
                    (4, wgpu::BindingResource::TextureView(output.pool_view())),
                ],
            ),
            marks: bind(
                device,
                "distill step marks",
                &self.marks_layout,
                &[
                    (0, output.marks().as_entire_binding()),
                    (1, band.as_entire_binding()),
                    (2, input_band.as_entire_binding()),
                    (3, error.as_entire_binding()),
                ],
            ),
        }
    }
}

/// How far a value interpolated from its cell's corners on `grid` can lie from the field's
/// own, for a field that changes no faster than a distance, in model units: the distance
/// to its nearest corner, at most half a cell's diagonal. A run nudges each value its step
/// reads outside its input's bricks by this much to see whether the result depends on it.
pub fn read_error(grid: &distill_core::SdfGrid) -> f32 {
    0.5 * 3.0_f32.sqrt() * distill_core::BRICK as f32 * grid.voxel_size
}

/// What [`StepRunner::script_groups`] gives.
struct ScriptGroups {
    read: wgpu::BindGroup,
    write: wgpu::BindGroup,
    marks: wgpu::BindGroup,
}

/// Dispatches enough workgroups of [`WORKGROUP_SIZE`]³ to cover `n` points.
fn dispatch_over(pass: &mut wgpu::ComputePass, n: glam::UVec3) {
    let groups = n.map(|n| n.div_ceil(WORKGROUP_SIZE));
    pass.dispatch_workgroups(groups.x, groups.y, groups.z);
}

/// A bind group of `entries`, each at its binding.
fn bind(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    entries: &[(u32, wgpu::BindingResource)],
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &entries
            .iter()
            .map(|(binding, resource)| wgpu::BindGroupEntry {
                binding: *binding,
                resource: resource.clone(),
            })
            .collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(source: &str) -> Result<Script, ScriptError> {
        Script::compile(source)
    }

    /// A script reads its input if it uses `d` or samples the field, and not if it only
    /// makes a shape of its own, even one that reads the grid.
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
        // Read only by a function it calls.
        assert!(reads(
            "fn grow(d: f32) -> f32 { return d - 0.1; }
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return grow(d); }"
        ));
    }

    /// A depth is worked out from the script's parameters, as a reach is.
    #[test]
    fn a_depth_follows_the_parameters_it_is_worked_out_from() {
        let script = compile(
            "override thickness: f32 = 0.2;
             override depth: f32 = thickness * 2.0;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(d, -d - thickness); }",
        )
        .unwrap();
        assert_eq!(script.depth(&[]).unwrap().unwrap(), 0.4000000059604645);
        assert_eq!(script.depth(&[("thickness", 0.5)]).unwrap().unwrap(), 1.0);
        assert!(script.reach(&[]).is_none());
        assert!(
            compile("fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }")
                .unwrap()
                .depth(&[])
                .is_none()
        );
    }

    /// An offset by a signed amount reads as deep as it shrinks and reaches as far as it
    /// grows; a negative one counts as none.
    #[test]
    fn a_signed_offset_works_out_its_reach_and_depth() {
        let script = compile(
            "override amount: f32 = 0.5;
             override reach: f32 = amount;
             override depth: f32 = -amount;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }",
        )
        .unwrap();
        assert_eq!(script.reach(&[]).unwrap().unwrap(), 0.5);
        assert_eq!(script.depth(&[]).unwrap().unwrap(), 0.0);
        assert_eq!(script.depth(&[("amount", -0.25)]).unwrap().unwrap(), 0.25);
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
    fn parameters_are_listed_with_their_defaults() {
        let script = compile(
            "override amount: f32 = 0.25;
             override count: u32;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount * f32(count); }",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            script.parameters(),
            [
                Parameter {
                    name: "amount".into(),
                    ty: ParameterType::F32,
                    default: Some(0.25),
                    required: false
                },
                Parameter {
                    name: "count".into(),
                    ty: ParameterType::U32,
                    default: None,
                    required: true
                },
            ]
        );
    }

    #[test]
    fn values_must_name_parameters_and_cover_required_ones() {
        let script = compile(
            "override amount: f32 = 0.25;
             override count: u32;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount * f32(count); }",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(script.check_values(&[("count", 2.0)]).is_ok());
        assert!(matches!(
            script.check_values(&[("amount", 1.0)]),
            Err(ScriptError::MissingParameter(name)) if name == "count"
        ));
        assert!(matches!(
            script.check_values(&[("count", 2.0), ("amout", 1.0)]),
            Err(ScriptError::UnknownParameter(name)) if name == "amout"
        ));
        for value in [-1.0, 2.5, f64::NAN, 5e9] {
            assert!(
                matches!(
                    script.check_values(&[("count", value)]),
                    Err(ScriptError::InvalidValue { .. })
                ),
                "count = {value}"
            );
        }
        for value in [f64::INFINITY, 1e39] {
            assert!(
                script
                    .check_values(&[("count", 1.0), ("amount", value)])
                    .is_err(),
                "amount = {value}"
            );
        }
    }

    #[test]
    fn values_must_suit_the_type() {
        use ParameterType::*;
        assert!(F32.accepts(-0.5) && !F32.accepts(f64::NAN) && !F32.accepts(1e39));
        assert!(I32.accepts(-3.0) && !I32.accepts(0.5) && !I32.accepts(3e9));
        assert!(U32.accepts(3e9) && !U32.accepts(-1.0) && !U32.accepts(5e9));
        assert!(Bool.accepts(0.0) && Bool.accepts(1.0) && !Bool.accepts(2.0));
    }

    #[test]
    fn parameters_have_their_types() {
        let script = compile(
            "override a: f32 = 1.0;
             override b: i32 = -2;
             override c: u32 = 3u;
             override e: bool = true;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 return select(d, d * a + f32(b) + f32(c), e);
             }",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let types: Vec<_> = script
            .parameters()
            .iter()
            .map(|p| (p.ty, p.default))
            .collect();
        use ParameterType::*;
        assert_eq!(
            types,
            [
                (F32, Some(1.0)),
                (I32, Some(-2.0)),
                (U32, Some(3.0)),
                (Bool, Some(1.0))
            ]
        );
    }

    #[test]
    fn reach_is_worked_out_from_the_values() {
        let script = compile(
            "override amount: f32 = 0.25;
             override reach: f32 = max(abs(amount) * 2.0 - 0.1, 0.0);
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let reach = |values: &[(&str, f64)]| script.reach(values).unwrap().unwrap();
        assert!((reach(&[]) - 0.4).abs() < 1e-6);
        assert!((reach(&[("amount", -1.0)]) - 1.9).abs() < 1e-6);
        // Shrinking reaches nowhere.
        assert_eq!(reach(&[("amount", 0.01)]), 0.0);
        // A value for the reach itself overrides it.
        assert_eq!(reach(&[("reach", 3.0)]), 3.0);
        // The reach is a parameter like any other.
        assert!(script.parameters().iter().any(|p| p.name == "reach"));
    }

    #[test]
    fn a_script_without_a_reach_has_none() {
        let script = compile("fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }")
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(script.reach(&[]).is_none());
    }

    #[test]
    fn a_reach_the_cpu_cannot_work_out_is_refused() {
        for reach in [
            "override reach: f32 = sin(amount);",
            "override reach: u32 = 1u;",
        ] {
            let error = compile(&format!(
                "override amount: f32 = 0.25;
                 {reach}
                 fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return d - amount; }}"
            ))
            .unwrap_err();
            assert!(
                matches!(error, ScriptError::Declared(REACH_PARAMETER)),
                "{reach}: {error}"
            );
        }
    }

    #[test]
    fn a_parameter_with_an_id_is_refused() {
        let error = compile(
            "@id(3) override amount: f32 = 1.0;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return d * amount; }",
        )
        .unwrap_err();
        assert!(
            matches!(&error, ScriptError::ParameterId(name) if name == "amount"),
            "{error}"
        );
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

    /// The line and column of an error in `source`, which must not compile.
    fn error_at(source: &str) -> (u32, u32, String) {
        let error = compile(source).unwrap_err();
        let location = error
            .location()
            .unwrap_or_else(|| panic!("no location for: {error}"));
        (location.line, location.column, error.to_string())
    }

    /// Comments and blank lines, which `wesl` drops from the WGSL it hands to naga.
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
