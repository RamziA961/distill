//! Checks that the uniforms that the app uploads have the layouts that its shaders expect.
//!
//! The raymarcher itself cannot be compiled here, because it imports `bevy_pbr` modules, which
//! only exist inside a running Bevy app. Its own types come from distill_gpu's shader library,
//! which can be compiled here.

use bevy::render::render_resource::ShaderType;
use naga::{Module, TypeInner, proc::Layouter};

use crate::preview::gpu_types::GpuSdfGrid;

/// Compiles and validates `source`. Imports of `distill::` are resolved from distill_gpu's
/// shader library, as Bevy does in the app.
fn compose(source: &str) -> Module {
    distill_gpu::shaders::compile_source(source)
        .unwrap_or_else(|e| panic!("{e}"))
        .module
}

/// The size in bytes of the global variable `name`. If it is an array, this is the size of one
/// element.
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
        "import distill::common_types::SdfGrid;\n\
         @group(0) @binding(0) var<uniform> grid: SdfGrid;\n",
    );
    assert_eq!(
        u64::from(binding_size(&module, "grid")),
        GpuSdfGrid::min_size().get()
    );
}

/// The docs have a page for each shader in `folder` and the folders in it. The names of the pages
/// start with `prefix`.
fn check_pages(folder: &std::path::Path, prefix: &str) {
    let listed = include_str!("shaders.rs");
    let (_, listed) = listed.split_once("shader_pages! {").unwrap();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let file = path.file_name().unwrap().to_str().unwrap();
        if path.is_dir() {
            check_pages(&path, &format!("{prefix}{file}_"));
        } else {
            let name = file.trim_end_matches(".wesl").trim_end_matches(".frag");
            let page = format!("{prefix}{name}");
            assert!(
                listed.split_whitespace().any(|listed| listed == page),
                "list {page} in `shader_pages!`"
            );
        }
    }
}

#[test]
fn every_shader_has_a_page() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src/shaders");
    check_pages(folder.as_ref(), "");
}
