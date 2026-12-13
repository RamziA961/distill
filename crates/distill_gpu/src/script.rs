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

use bytemuck::{Pod, Zeroable};
use distill_core::BRICK;
use wgpu::util::DeviceExt;

use crate::{
    SparseSdf,
    shaders::{self, ShaderError},
    sparse,
    voxelize::SDF_FORMAT,
};

/// The function every script defines.
pub const ENTRY_FUNCTION: &str = "sdf";

/// The parameter a script declares to say how far, in model units, it can move the surface
/// outward: `override reach: f32 = amount;`. The grid leaves that much room around the
/// mesh for it.
pub const REACH_PARAMETER: &str = "reach";

/// Must match `@workgroup_size` of `distill_script_corners` in [`HOST_ENTRY`] and of
/// `choose` in `step.wesl`.
const WORKGROUP_SIZE: u32 = 4;

/// The most cells about a cell with an input brick that get one too, however far a step
/// says it reaches: each more costs every cell a shell of table reads, and a surface moved
/// far moves smoothly, where the corners find it.
const MOST_REACH_CELLS: u32 = 2;

/// Appended to every script: runs its `sdf` at every corner of the grid's cells, then at
/// every voxel of the bricks `step.wesl` gives out. Appended rather than prepended so
/// errors in the script keep its own line numbers.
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

@compute @workgroup_size(9, 9, 1)
fn distill_script_bricks(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    let slot = group.x + group.y * 65535u;
    if (!distill::script::is_brick(slot)) {
        return;
    }
    for (var z = 0u; z < 9u; z++) {
        let texel = vec3<u32>(local.xy, z);
        let id = distill::script::brick_voxel(slot, texel);
        let d = distill::script::input(id);
        distill::script::write_brick(slot, texel, sdf(distill::script::voxel_center(id), d), d);
    }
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
        "`override {REACH_PARAMETER}` must be an f32 worked out from numbers and the script's \
         other parameters, with + - * /, abs, min, max and clamp"
    )]
    Reach,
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

        let module = shaders::compile_source(&format!("{source}{HOST_ENTRY}"))?;
        let parameters = parameters(&module)?;
        let script = Self { module, parameters };
        // Worked out from the defaults, with a value of 0 for parameters that have none,
        // to refuse a reach that cannot be worked out on the CPU.
        if script.reach(&[]).is_some_and(|reach| reach.is_err()) {
            return Err(ScriptError::Reach);
        }
        Ok(script)
    }

    /// How far, in model units, the script says it can move the surface outward with
    /// `values` for its parameters, from its [`REACH_PARAMETER`]: `None` if it declares
    /// none. A reach below zero, or not a number, is zero.
    pub fn reach(&self, values: &[(&str, f64)]) -> Option<Result<f64, ScriptError>> {
        let (_, reach) = self
            .module
            .overrides
            .iter()
            .find(|(_, o)| o.name.as_deref() == Some(REACH_PARAMETER))?;
        let is_f32 = matches!(
            self.module.types[reach.ty].inner,
            TypeInner::Scalar(naga::Scalar::F32)
        );
        let given = values
            .iter()
            .find(|(name, _)| *name == REACH_PARAMETER)
            .map(|&(_, value)| value);
        let value = match (is_f32, given, reach.init) {
            (false, _, _) => None,
            (true, Some(value), _) => Some(value),
            (true, None, Some(init)) => evaluate(&self.module, init, values),
            (true, None, None) => Some(0.0),
        };
        Some(
            value
                .map(|reach| if reach > 0.0 { reach } else { 0.0 })
                .ok_or(ScriptError::Reach),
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
    /// How far, in model units, it says it moves the surface outward.
    reach: f32,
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
        script.check_values(values)?;
        let reach = script.reach(values).transpose()?.unwrap_or(0.0) as f32;
        // The checks above should leave nothing for wgpu to refuse, but if it does, report
        // it here rather than leave a broken pipeline to fail when it runs.
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("distill script"),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(script.module.clone())),
        });
        let pipeline = |entry_point| {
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
        };
        let corners = pipeline("distill_script_corners");
        let bricks = pipeline("distill_script_bricks");
        if let Some(error) = futures_lite::future::block_on(scope.pop()) {
            return Err(ScriptError::Pipeline(error.to_string()));
        }
        Ok(Self {
            corners,
            bricks,
            reach,
        })
    }
}

/// `StepSettings` in `script.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuStepSettings {
    steepness: f32,
    reach_cells: u32,
}

/// Runs script steps from one sparse field into another: see `script.wesl` and
/// `step.wesl`. Steps are built for it with [`ScriptStep::new`].
pub struct StepRunner {
    read_layout: wgpu::BindGroupLayout,
    write_layout: wgpu::BindGroupLayout,
    dispatch_layout: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    choose: wgpu::ComputePipeline,
    arguments: wgpu::ComputePipeline,
}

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
        let storage = |binding| {
            entry(
                binding,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            )
        };
        let write_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("distill step output"),
            entries: &[
                storage(0),
                storage(1),
                storage(2),
                storage(3),
                entry(
                    4,
                    wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: SDF_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D3,
                    },
                ),
                entry(
                    5,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let dispatch_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("distill step dispatch"),
            entries: &[storage(0)],
        });
        let pipeline_layout = |groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("distill step"),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let layout = pipeline_layout(&[Some(&read_layout), Some(&write_layout)]);
        let arguments_layout = pipeline_layout(&[
            Some(&read_layout),
            Some(&write_layout),
            Some(&dispatch_layout),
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
            arguments: pipeline("arguments", &arguments_layout),
            read_layout,
            write_layout,
            dispatch_layout,
            layout,
        })
    }

    /// Records the passes running `step` from `input` into `output`, two fields on the
    /// same grid: the script at every corner, the cells near the output's surface given
    /// bricks, and the script at every voxel of those the pool holds, all on the GPU. The
    /// output's surface is taken to be no steeper than `steepness` when choosing them,
    /// taken as at least 1.
    pub fn run(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        step: &ScriptStep,
        input: &SparseSdf,
        output: &SparseSdf,
        steepness: f32,
    ) {
        let grid = input.grid();
        debug_assert_eq!(grid, output.grid(), "a step reads and writes one grid");
        let cell_width = BRICK as f32 * grid.voxel_size;
        let settings = GpuStepSettings {
            steepness: if steepness.is_finite() {
                steepness.max(1.0)
            } else {
                1.0
            },
            reach_cells: ((step.reach / cell_width).ceil() as u32).min(MOST_REACH_CELLS),
        };
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("distill step settings"),
            contents: bytemuck::bytes_of(&settings),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let read = input.read_group(device, &self.read_layout);
        let write = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distill step output"),
            layout: &self.write_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: output.coarse().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output.table().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: output.brick_cells().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: output.counter().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(output.pool_view()),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        encoder.clear_buffer(output.counter(), 0, None);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill step"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, &read, &[]);
        pass.set_bind_group(1, &write, &[]);
        let cells = sparse::cells(grid);
        let corners = cells + 1;
        pass.set_pipeline(&step.corners);
        pass.dispatch_workgroups(
            corners.x.div_ceil(WORKGROUP_SIZE),
            corners.y.div_ceil(WORKGROUP_SIZE),
            corners.z.div_ceil(WORKGROUP_SIZE),
        );
        pass.set_pipeline(&self.choose);
        pass.dispatch_workgroups(
            cells.x.div_ceil(WORKGROUP_SIZE),
            cells.y.div_ceil(WORKGROUP_SIZE),
            cells.z.div_ceil(WORKGROUP_SIZE),
        );
        let dispatch = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distill step dispatch"),
            layout: &self.dispatch_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: output.dispatch().as_entire_binding(),
            }],
        });
        pass.set_pipeline(&self.arguments);
        pass.set_bind_group(2, &dispatch, &[]);
        pass.dispatch_workgroups(1, 1, 1);
        drop(pass);
        // A pass of its own, as a dispatch cannot read its workgroups from a buffer bound
        // for writing.
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill step bricks"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, &read, &[]);
        pass.set_bind_group(1, &write, &[]);
        pass.set_pipeline(&step.bricks);
        pass.dispatch_workgroups_indirect(output.dispatch(), 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(source: &str) -> Result<Script, ScriptError> {
        Script::compile(source)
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
            assert!(matches!(error, ScriptError::Reach), "{reach}: {error}");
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
