//! Compiles and validates the WGSL shaders without a GPU, and checks that the buffers the
//! app uploads have the sizes the shaders expect.
//!
//! The raymarcher is not covered: it imports `bevy_pbr` modules, which are only available
//! inside a running Bevy app.

use std::fs;

use bevy::render::render_resource::ShaderType;
use naga::{Module, TypeInner, proc::Layouter};
use naga_oil::compose::{ComposableModuleDescriptor, Composer, NagaModuleDescriptor};

use crate::gpu_types::GpuSdfGrid;

/// Shared modules by asset path, each after the modules it imports.
const SHARED_MODULES: &[&str] = &[
    "shaders/common_types.wgsl",
    "shaders/distance_fns.wgsl",
    "shaders/util_fns.wgsl",
];

fn read(path: &str) -> String {
    let full = format!("{}/assets/{path}", env!("CARGO_MANIFEST_DIR"));
    fs::read_to_string(&full).unwrap_or_else(|e| panic!("cannot read {full}: {e}"))
}

/// Composes and validates the shader at `path`, resolving imports the way Bevy does for
/// asset paths: `#import "shaders/x.wgsl"` names the module `"shaders/x.wgsl"`, quotes
/// included.
fn compose(path: &str) -> Module {
    let mut composer = Composer::default();
    for module in SHARED_MODULES {
        let source = read(module);
        let added = composer.add_composable_module(ComposableModuleDescriptor {
            source: &source,
            file_path: module,
            as_name: Some(format!("\"{module}\"")),
            ..Default::default()
        });
        if let Err(e) = added {
            panic!("{}", e.emit_to_string(&composer));
        }
    }

    let source = read(path);
    let module = composer.make_naga_module(NagaModuleDescriptor {
        source: &source,
        file_path: path,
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
fn voxelizer_validates_and_matches_uploaded_layouts() {
    let module = compose("shaders/voxelizer.compute.wgsl");

    assert_eq!(
        binding_size(&module, "triangles") as usize,
        size_of::<distill_core::GpuTriangle>()
    );
    assert_eq!(
        binding_size(&module, "bvh_nodes") as usize,
        size_of::<distill_core::GpuBvhNode>()
    );
    assert_eq!(
        u64::from(binding_size(&module, "grid")),
        GpuSdfGrid::min_size().get()
    );
}
