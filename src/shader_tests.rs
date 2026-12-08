//! Checks that the uniforms the app uploads have the layouts its shaders expect.
//!
//! The raymarcher itself cannot be composed here: it imports `bevy_pbr` modules, which are
//! only available inside a running Bevy app. Its own types come from distill_gpu's shader
//! library, which can.

use bevy::render::render_resource::ShaderType;
use naga::{Module, TypeInner, proc::Layouter};
use naga_oil::compose::NagaModuleDescriptor;

use crate::gpu_types::GpuSdfGrid;

/// Composes and validates `source`, resolving `distill::` imports from distill_gpu's shader
/// library as the app does at runtime.
fn compose(source: &str) -> Module {
    let mut composer = distill_gpu::shaders::composer().unwrap_or_else(|e| panic!("{e}"));
    let module = composer.make_naga_module(NagaModuleDescriptor {
        source,
        file_path: "shader_tests.wgsl",
        ..Default::default()
    });
    module.unwrap_or_else(|e| panic!("{}", e.emit_to_string(&composer)))
}

/// Size in bytes of the global variable `name`, or of one element if it is an array.
fn binding_size(module: &Module, name: &str) -> u32 {
    let mut layouter = Layouter::default();
    layouter.update(module.to_ctx()).unwrap();

    let (_, global) = module
        .global_variables
        .iter()
        .find(|(_, g)| g.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no global named {name}"));

    match module.types[global.ty].inner {
        TypeInner::Array { stride, .. } => stride,
        _ => layouter[global.ty].size,
    }
}

#[test]
fn raymarcher_grid_uniform_matches_the_shared_struct() {
    let module = compose(
        "#import distill::common_types::SdfGrid\n\
         @group(0) @binding(0) var<uniform> grid: SdfGrid;\n",
    );
    assert_eq!(
        u64::from(binding_size(&module, "grid")),
        GpuSdfGrid::min_size().get()
    );
}
