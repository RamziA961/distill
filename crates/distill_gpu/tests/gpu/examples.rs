//! Runs each of the examples in the library's docs on a model.

use distill_core::{Aabb, SdfGrid};
use distill_gpu::shaders::{example_script, functions};
use glam::Vec3;

use super::scripts::run;
use test_tag::tag;

/// A block that is not centred, so that turning, mirroring or twisting it makes a difference.
const BLOCK: &str = "import distill::sdf::box;
fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return box(p - vec3<f32>(0.1, 0.0, 0.05), vec3<f32>(0.5, 0.7, 0.35));
}";

/// Every example must change the model and leave a solid within the grid. Whether the result
/// looks right is for a person to judge.
#[tag(scripts, slow)]
#[test]
fn every_example_changes_the_model() {
    let grid = SdfGrid::fit(&Aabb::new(Vec3::NEG_ONE, Vec3::ONE), 64, 4).unwrap();
    let block = run(&grid, &[(BLOCK, &[])]);
    let mut wrong = Vec::new();
    for function in functions() {
        for example in &function.examples {
            let script = example_script(example);
            let model = run(&grid, &[(BLOCK, &[]), (&script, &[])]);
            // Only compare values near one of the two surfaces, as a step says little about what
            // is far from its own.
            let moved = (block.iter().zip(&model))
                .filter(|(before, after)| before.abs().min(after.abs()) < 2.0 * grid.voxel_size)
                .map(|(before, after)| (before - after).abs())
                .fold(0.0, f32::max);
            let inside = model.iter().filter(|&&d| d < 0.0).count();
            if !model.iter().all(|d| d.is_finite()) {
                wrong.push(format!("{} gives what is no number", function.name));
            } else if moved < 0.005 {
                wrong.push(format!("{} changes nothing", function.name));
            } else if inside == 0 || inside == model.len() {
                wrong.push(format!("{} leaves no surface", function.name));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
