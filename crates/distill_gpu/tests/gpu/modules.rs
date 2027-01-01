//! Tests steps that share the modules of their object, on an impeller that was made without them.

use distill_core::{Aabb, Distances, Field, SdfGrid};
use distill_gpu::{Band, ExactSurface, ScriptStep, SparseSdf, StepRunner, read_sparse};
use distill_script::{Modules, Script};
use glam::Vec3;

use super::{gpu, made, record};

macro_rules! steps {
    ($folder:literal) => {
        [
            include_str!(concat!("modules/", $folder, "/0_hub.wesl")),
            include_str!(concat!("modules/", $folder, "/1_full_blades.wesl")),
            include_str!(concat!("modules/", $folder, "/2_short_blades.wesl")),
            include_str!(concat!("modules/", $folder, "/3_cut_to_size.wesl")),
            include_str!(concat!("modules/", $folder, "/4_pocket_in_the_back.wesl")),
            include_str!(concat!("modules/", $folder, "/5_bore_and_keyway.wesl")),
        ]
    };
}
const BEFORE: [&str; 6] = steps!("before");
const AFTER: [&str; 6] = steps!("after");
const PASSAGE: &str = include_str!("modules/passage.wesl");

fn modules(passage: &str) -> Modules {
    let modules = [
        ("passage", passage),
        ("wheel", include_str!("modules/wheel.wesl")),
        ("blades", include_str!("modules/blades.wesl")),
    ];
    Modules::compile(
        &modules
            .map(|(name, text)| (name.into(), text.into()))
            .into(),
    )
}

fn scripts(steps: &[impl AsRef<str>], modules: &Modules) -> Vec<Script> {
    let compiled = steps
        .iter()
        .map(|step| Script::compile_with(step.as_ref(), modules));
    compiled
        .map(|script| script.unwrap_or_else(|e| panic!("{e}")))
        .collect()
}

/// The impeller without modules, with the hub at another distance. This has to be changed in four
/// scripts.
fn before(hub_r: &str) -> Vec<Script> {
    let steps: Vec<_> = (BEFORE.iter())
        .map(|step| {
            step.replace("hub_r: f32 = 43.0", &format!("hub_r: f32 = {hub_r}"))
                .replace(
                    "HUB: vec2<f32> = vec2<f32>(43.0",
                    &format!("HUB: vec2<f32> = vec2<f32>({hub_r}"),
                )
        })
        .collect();
    scripts(&steps, &Modules::default())
}

/// The impeller with modules. The number is changed as when the user drags it, so that nothing is
/// compiled again.
fn dragged(hub_r: &str) -> Vec<Script> {
    let changed = modules(&PASSAGE.replace("hub_r: f32 = 43.0", &format!("hub_r: f32 = {hub_r}")));
    let scripts = scripts(&AFTER, &modules(PASSAGE));
    let scripts = scripts.iter().zip(AFTER);
    scripts
        .map(|(s, text)| {
            s.with_numbers_of(text, &changed)
                .expect("only a number changed")
        })
        .collect()
}

fn grid() -> SdfGrid {
    let bounds = Aabb::new(Vec3::new(-52.0, -20.0, -52.0), Vec3::new(52.0, 29.0, 52.0));
    SdfGrid::fit(&bounds, 128, 4).unwrap()
}

/// The distances at every voxel, computed exactly.
fn exact(scripts: &[Script]) -> Vec<f32> {
    let (device, queue) = gpu();
    let grid = grid();
    let values: Vec<_> = scripts.iter().map(|s| s.values(&[]).unwrap()).collect();
    let steps: Vec<_> = scripts.iter().zip(&values).collect();
    let mut surface = made(ExactSurface::new(&device, &queue, &steps, &grid, 200.0));
    let points: Vec<_> = grid.indices().map(|v| grid.voxel_center(v)).collect();
    made(surface.at(&points))
}

fn most_apart(one: &[f32], other: &[f32]) -> f32 {
    assert_eq!(one.len(), other.len());
    one.iter()
        .zip(other)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max)
}

#[test]
fn an_impeller_is_the_same_with_modules() {
    let [first, second] = ["43.0", "40.0"].map(|hub_r| {
        let with_modules = exact(&dragged(hub_r));
        let apart = most_apart(&exact(&before(hub_r)), &with_modules);
        assert!(apart < 1e-3, "{apart}");
        with_modules
    });
    assert!(most_apart(&first, &second) > 1.0, "the change does nothing");
}

/// The same on the grid, as the preview runs them.
#[test]
fn a_dragged_module_changes_the_grid() {
    let (device, queue) = gpu();
    let grid = grid();
    let runner = made(StepRunner::new(&device));
    let run = |script: &Script| {
        let step = made(ScriptStep::new(
            &device,
            &runner,
            script,
            script.values(&[]).unwrap(),
        ));
        let cells = grid.resolution.map(|n| n.div_ceil(distill_core::BRICK));
        let [blank, out] =
            [(); 2].map(|()| SparseSdf::new(&device, &grid, cells.element_product()).unwrap());
        let mut encoder = device.create_command_encoder(&Default::default());
        let work = runner.work(
            &device,
            &step,
            blank.banded(Band::EVERYWHERE),
            out.banded(Band::EVERYWHERE),
        );
        record(&device, &mut encoder, &work);
        queue.submit([encoder.finish()]);
        let field = read_sparse(&device, &queue, &out).unwrap();
        let field = Field::sparse(&field);
        grid.indices()
            .map(|v| field.sample(grid.voxel_center(v)))
            .collect::<Vec<f32>>()
    };
    for hub_r in ["43.0", "40.0"] {
        let apart = most_apart(&run(&before(hub_r)[0]), &run(&dragged(hub_r)[0]));
        assert!(apart < 1e-3, "{apart}");
    }
}
