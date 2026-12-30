//! Joins the scripts of a pipeline into one function, `field`, which gives the exact distance at
//! any point.
//!
//! On a grid, a step looks up what the step before it stored. Here it calls the step before
//! instead. The scripts themselves and the library stay the same. Only two small modules of the
//! library are replaced: `script_input`, which reads the step before, and `sparse_field`, which
//! gives the grid's size. If the first joined step reads a stored field, its library keeps the real
//! `sparse_field`.
//!
//! The steps are packed like boxes in boxes. Each is a WESL package named `step`, and has the
//! library as a package of its own inside it. That library's `script_input` has the step before
//! inside it, and so on. This way the compiler finds the right library for each script, however the
//! script imports it, and keeps the names of all the scripts apart.

use std::borrow::Cow;

use distill_core::SdfGrid;
use wesl::syntax::ModulePath;

use super::{ExactError, ExactStart};
use crate::{
    Script, ScriptValues,
    shaders::{LIBRARY, PACKAGE, module_in, package_in},
};

/// In how many places the first joined step may be called for one distance. Each step calls those
/// before it wherever it reads its input, so the number multiplies from step to step. Beyond this,
/// compiling takes many seconds and running takes minutes.
const MOST_READS: u32 = 8;

/// In how many places a stored field may be read for one distance, if the step that reads it runs
/// more than once. A read costs far less than running a step, but the code of the step that reads is
/// copied for each time it runs. A Voronoi web that ran seven times took 24 seconds to compile.
const MOST_STORED_READS: u32 = 80;

/// The distance after a step, given that `distill` is the library made for that step.
const FIELD: &str = "import package::script::sdf;
    import distill::script::sample_sdf;
    fn field(p: vec3<f32>) -> f32 { return sdf(p, sample_sdf(p)); }";

/// The same for a script that does not use `d`. Working `d` out would run the steps before for
/// nothing, and twice as often with every such step.
const FIELD_WITHOUT_DISTANCE: &str = "import package::script::sdf;
    fn field(p: vec3<f32>) -> f32 { return sdf(p, 0.0); }";

/// The modules that join `steps`, for a shader that imports `step::field::field`. The first step
/// reads `start`. The result is for `grid` only, because its size is built in.
pub(super) fn join(
    steps: &[(&Script, &ScriptValues)],
    grid: &SdfGrid,
    start: &ExactStart,
) -> Result<Vec<(ModulePath, Cow<'static, str>)>, ExactError> {
    if steps.is_empty() {
        return Err(ExactError::NoSteps);
    }
    let mut modules = Vec::new();
    let mut package = "step".to_string();
    // The last step is the outermost.
    for (step, (script, values)) in steps.iter().enumerate().rev() {
        let source = script.with_values(values).into();
        modules.push((module_in(&package, "script"), source));
        let field = if script.uses_distance() {
            FIELD
        } else {
            FIELD_WITHOUT_DISTANCE
        };
        modules.push((module_in(&package, "field"), field.into()));
        let library = package_in(&package, PACKAGE);
        let before = if step == 0 {
            Before::Start(start)
        } else {
            Before::Step
        };
        for file in LIBRARY {
            let source = match file.name {
                "sparse_field" if !before.is_stored() => size_of(grid).into(),
                "script_input" => input(&before, values.millimetres_per_unit()).into(),
                _ => file.source.into(),
            };
            modules.push((module_in(&library, file.name), source));
        }
        package = package_in(&library, "step");
    }
    Ok(modules)
}

/// Stands in for `sparse_field.wesl`, with only the size of `grid`.
fn size_of(grid: &SdfGrid) -> String {
    let [x, y, z] = grid.min.to_array();
    let [across, up, along] = grid.resolution.to_array();
    format!(
        "import package::common_types::SdfGrid;
         const grid = SdfGrid(vec3<f32>({x:?}, {y:?}, {z:?}), {:?},
             vec3<u32>({across}u, {up}u, {along}u));",
        grid.voxel_size
    )
}

/// Where a joined step gets the distance before it.
enum Before<'a> {
    Start(&'a ExactStart),
    /// From the step before, which is joined too.
    Step,
}

impl Before<'_> {
    /// Whether the step reads a stored field, for which it needs the field's bindings.
    fn is_stored(&self) -> bool {
        matches!(self, Self::Start(ExactStart::Stored(_)))
    }
}

/// Stands in for `script_input.wesl` in the library of a step that reads `before`.
fn input(before: &Before, millimetres_per_unit: f32) -> String {
    let (import, read) = match before {
        Before::Start(ExactStart::Blank(blank)) => ("", format!("return {blank:?};")),
        // The scripts only have to know which values were held while they run on a grid.
        Before::Start(ExactStart::Stored(_)) => (
            "import package::sparse::field_held_near;",
            "var ignored = true; return field_held_near(p, &ignored);".to_string(),
        ),
        Before::Step => ("import step::field::field;", "return field(p);".to_string()),
    };
    format!(
        "{import}
         const model_unit: f32 = {millimetres_per_unit:?};
         fn read_input(p: vec3<f32>, held: ptr<function, bool>) -> f32 {{ {read} }}"
    )
}

/// See [`super::ExactSurface::first_step`].
pub(super) fn first_step(scripts: &[&Script]) -> usize {
    // How often `step` runs for one distance, if it is joined to all the steps after it.
    let mut runs = 1u32;
    for (step, script) in scripts.iter().enumerate().skip(1).rev() {
        let reads = runs.saturating_mul(script.input_reads().max(1));
        if reads > MOST_READS {
            // The steps before are not joined. This one still is if it does not run too often. If
            // it runs only once, joining it costs no more than its own step did.
            let is_joined = runs == 1 || reads <= MOST_STORED_READS;
            return if is_joined { step } else { step + 1 };
        }
        runs = reads;
    }
    0
}

#[cfg(test)]
mod tests {
    use distill_core::{LengthUnit, ModelUnit};
    use glam::{UVec3, Vec3};

    use super::*;
    use crate::shaders::compile_with;

    const HOST: &str = "import step::field::field;
        @compute @workgroup_size(1) fn main() { _ = field(vec3<f32>(0.0)); }";

    fn joined(sources: &[&str], unit: Option<ModelUnit>) -> Result<String, ExactError> {
        let scripts: Vec<_> = (sources.iter())
            .map(|source| Script::compile(source).unwrap_or_else(|e| panic!("{e}")))
            .collect();
        let values: Vec<_> = (scripts.iter())
            .map(|script| script.values_on(unit, &[]).unwrap())
            .collect();
        let steps: Vec<_> = scripts.iter().zip(&values).collect();
        let grid = SdfGrid {
            min: Vec3::splat(-1.0),
            voxel_size: 0.125,
            resolution: UVec3::splat(16),
        };
        let modules = join(&steps, &grid, &ExactStart::Blank(20.0))?;
        Ok(compile_with(HOST, &modules)?.wgsl)
    }

    const BALL: &str = "override radius: f32 = 0.5;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return min(d, length(p) - radius); }";
    const NORMAL: &str = "import distill::script::surface_normal;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.1 * surface_normal(p).y; }";
    const BLUR: &str = "import distill::script::blur;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return blur(p, 0.1); }";

    #[test]
    fn scripts_with_the_same_names_are_joined() {
        joined(&[BALL, BALL, BALL], None).unwrap();
    }

    #[test]
    fn values_are_written_in_as_the_script_gets_them() {
        let source = "@unit(mm) override wall: f32 = 2.0;
            override count: u32 = 3u;
            override half: f32 = 0.25;
            override whole: f32 = half * 2.0;
            override on: bool = true;
            override turn: i32 = -4;
            fn sdf(p: vec3<f32>, d: f32) -> f32 {
                return select(d, wall, on) + f32(count) + whole + f32(turn);
            }";
        let unit = ModelUnit::new(1.0, LengthUnit::Centimetres).unwrap();
        let wgsl = joined(&[source], Some(unit)).unwrap();
        for value in ["0.2", "3u", "0.25", "true", "-4"] {
            assert!(wgsl.contains(value), "{value} is not in\n{wgsl}");
        }
    }

    /// The same `script.wesl` has to work on a grid and in a joined script.
    #[test]
    fn the_functions_for_scripts_can_be_joined() {
        let source = "import distill::script::{voxel_size, mm, cm, metres, inches, voxel_center,
                surface_normal_over};
            fn sdf(p: vec3<f32>, d: f32) -> f32 {
                return voxel_size() + mm(1.0) + cm(1.0) + metres(1.0) + inches(1.0)
                    + voxel_center(vec3<u32>(0u)).x + surface_normal_over(p, 0.1).x;
            }";
        joined(&[BALL, source], None).unwrap();
        // A first step may read as often as it likes, as nothing runs before it.
        joined(&[BLUR], None).unwrap();
    }

    /// Which of the scripts in `sources` is the first to be joined.
    fn first(sources: &[&str]) -> usize {
        let scripts = sources.iter().map(|source| Script::compile(source));
        let scripts: Vec<_> = scripts
            .map(|s| s.unwrap_or_else(|e| panic!("{e}")))
            .collect();
        first_step(&scripts.iter().collect::<Vec<_>>())
    }

    #[test]
    fn a_step_that_reads_too_much_is_the_first_one_joined() {
        assert_eq!(first(&[]), 0);
        assert_eq!(first(&[BLUR]), 0);
        assert_eq!(first(&[BALL, NORMAL]), 0);
        assert_eq!(first(&[BALL, BLUR]), 1);
        assert_eq!(first(&[BALL, BLUR, BALL, BALL]), 1);
        assert_eq!(first(&[BALL, BLUR, BALL, BLUR, BALL]), 3);
        let looped = "import distill::script::sample_sdf;
            fn sdf(p: vec3<f32>, d: f32) -> f32 {
                var least = 1.0;
                for (var i = 0; i < 9; i++) {
                    least = min(least, sample_sdf(p + f32(i)));
                }
                return least;
            }";
        assert_eq!(first(&[BALL, looped]), 1);
    }

    /// Otherwise, the many reads of the first step would be copied for each time it runs.
    #[test]
    fn a_heavy_step_that_runs_often_is_stored_too() {
        let twice = "import distill::script::sample_sdf;
            fn sdf(p: vec3<f32>, d: f32) -> f32 {
                return min(sample_sdf(p + 0.1), sample_sdf(p - 0.1));
            }";
        assert_eq!(first(&[BALL, BLUR, twice, BALL]), 1);
        assert_eq!(first(&[BALL, BLUR, NORMAL, BALL]), 2);
    }

    /// As many steps as possible stay exact. The shape between the two steps that ask for the
    /// normal keeps its edges.
    #[test]
    fn no_more_steps_are_left_out_than_needed() {
        assert_eq!(first(&[BALL, NORMAL, BALL, NORMAL]), 1);
    }

    /// No way to name a function of the library may reach the grid instead of the step before.
    #[test]
    fn every_way_to_import_reads_the_step_before() {
        for (import, call) in [
            ("import distill::script::sample_sdf;", "sample_sdf"),
            ("import distill::{script::sample_sdf};", "sample_sdf"),
            ("import distill::script::sample_sdf as read;", "read"),
            ("import distill::script;", "script::sample_sdf"),
            ("", "distill::script::sample_sdf"),
        ] {
            let source = format!(
                "{import} fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return {call}(p + 0.1); }}"
            );
            let wgsl = joined(&[BALL, &source], None).unwrap();
            assert!(!wgsl.contains("@binding"), "{source} reads the grid");
        }
    }

    /// The compiler would copy the first step as often as it is called, and the calls double with
    /// every step that is asked for a distance that the next one ignores.
    #[test]
    fn a_distance_that_a_script_ignores_is_not_worked_out() {
        let moved = "import distill::script::sample_sdf;
            fn sdf(p: vec3<f32>, d: f32) -> f32 { return sample_sdf(p + 0.1); }";
        let wgsl = joined(&[BALL, moved], None).unwrap();
        let calls = wgsl.matches("sample_sdf(p").count();
        assert_eq!(calls, 4, "each step has one call and one declaration");
    }

    #[test]
    fn a_parameter_that_is_left_out_is_no_problem() {
        let source = "@if(false) override old: f32 = 1.0;
            fn sdf(p: vec3<f32>, d: f32) -> f32 { return d + 0.1; }";
        joined(&[BALL, source], None).unwrap();
    }

    /// Only one branch runs, but the compiler copies the steps before into each of them.
    #[test]
    fn reads_in_every_branch_count() {
        let source = "import distill::script::sample_sdf;
            override way: u32 = 0u;
            fn sdf(p: vec3<f32>, d: f32) -> f32 {
                switch way {
                    case 0u: { return sample_sdf(p + 0.1); }
                    case 1u: { return sample_sdf(p + 0.2); }
                    default: { return sample_sdf(p + 0.3); }
                }
            }";
        assert_eq!(first(&[BALL, source, source]), 1);
    }

    #[test]
    fn a_pipeline_without_steps_has_no_surface() {
        assert_eq!(joined(&[], None), Err(ExactError::NoSteps));
    }
}
