//! How far from its surface each field holds its values in bricks. This is as far as the next
//! step was measured to read, and is worked out backwards from the result to the voxelized mesh.

use std::{borrow::Borrow, sync::Arc};

use distill_core::SdfGrid;
use distill_gpu::Reads;

use super::{
    reads::StepReads,
    wanted::{StepKey, StepPlan, Wanted},
};
use crate::{MeshBand, VoxelizedSdf, steps::StepProgram};

/// The bands for each step's output, and for the voxelized mesh. A band says how much further
/// from the surface a field holds its values in bricks than every field does anyway. For steps
/// that run, these come from [`program_bands`]. The other steps have no output of their own.
pub(super) fn bands(steps: &[(StepKey, StepPlan)], reads: &[Reads]) -> (Vec<MeshBand>, MeshBand) {
    let programs: Vec<_> = steps
        .iter()
        .filter_map(|(_, plan)| plan.program())
        .collect();
    let (bands, read) = program_bands(&programs, reads);
    let mut bands = bands.into_iter();
    let by_step = steps.iter().map(|(_, plan)| {
        let running = plan.program().and_then(|_| bands.next());
        running.unwrap_or_default()
    });
    (by_step.collect(), read)
}

/// The bands for the output of each of `programs`, the steps that run, in order, and for the
/// voxelized mesh, in model units. They say how much further from the surface a field holds its
/// values in bricks than every field does anyway. `reads` says how far each step reads past its
/// output's band.
///
/// This is worked out backwards from the result, which only needs the band around its surface.
/// Each earlier field must reach as far as the next step reads: as far as that step's output
/// band, plus how far it reads past that. A step that reads its input only at the surface, or
/// not at all, needs nothing more from it.
pub(super) fn program_bands(
    programs: &[impl Borrow<Arc<StepProgram>>],
    reads: &[Reads],
) -> (Vec<MeshBand>, MeshBand) {
    let mut bands = vec![MeshBand::default(); programs.len()];
    let mut read = MeshBand::default();
    for (step, program) in programs.iter().enumerate().rev() {
        bands[step] = read;
        let reads = reads.get(step).copied().unwrap_or_default();
        read = if program.borrow().reads_past_surface() {
            let either = read.inside.max(read.outside);
            MeshBand {
                inside: either + reads.inside.max(0.0),
                outside: either + reads.outside.max(0.0),
            }
        } else {
            MeshBand::default()
        };
    }
    (bands, read)
}

/// How far each step of `wanted` that runs reads past its output's band, according to what
/// `reads` knows about these steps.
pub(super) fn reads_of(reads: &mut StepReads, wanted: &Wanted) -> Vec<Reads> {
    reads.set_steps(wanted.fingerprint(), wanted.programs().count());
    reads.reads()
}

/// How much more than its first step reads the voxelized mesh's band may hold, in voxels, before
/// the mesh is voxelized again to hold less. This is two cells, so that dragging a value back
/// and forth does not voxelize the mesh again on every change.
const BAND_SLACK: f32 = 2.0 * distill_core::BRICK as f32;

/// The band that a mesh voxelized on `grid` should change to, if it holds `held` and its first
/// step reads `wanted`. Returns `None` if the band can stay. It has to change if it holds too
/// little, or if it holds more than [`BAND_SLACK`] too much. The new band is rounded up to whole
/// cells, because bricks cover whole cells.
fn wanted_mesh_band(held: MeshBand, grid: &SdfGrid, wanted: MeshBand) -> Option<MeshBand> {
    let voxels = |units: f32| units.max(0.0) / grid.voxel_size;
    // Allow a hundredth of a voxel, because a band that was rounded to cells is not quite the
    // same after converting it back from voxels.
    let side = |held: f32, wanted: f32| {
        let (held, wanted) = (voxels(held), voxels(wanted));
        held < wanted - 0.01 || held > wanted + BAND_SLACK
    };
    if !side(held.inside, wanted.inside) && !side(held.outside, wanted.outside) {
        return None;
    }
    let cell = distill_core::BRICK as f32;
    let cells = |units: f32| (voxels(units) / cell - 0.01).ceil().max(0.0) * cell * grid.voxel_size;
    let band = MeshBand {
        inside: cells(wanted.inside),
        outside: cells(wanted.outside),
    };
    (band != held).then_some(band)
}

/// The band to voxelize a mesh with, so that its first step can read `wanted`. If the band of
/// the current `voxelized` mesh will do, it is kept.
pub(super) fn band_to_hold(voxelized: Option<&VoxelizedSdf>, wanted: MeshBand) -> MeshBand {
    voxelized.map_or(wanted, |voxelized| {
        let held = voxelized.band;
        wanted_mesh_band(held, &voxelized.grid, wanted).unwrap_or(held)
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use distill_gpu::Band;
    use distill_script::Script;

    use super::*;
    use crate::steps::{ScriptProgram, StepProgram};

    fn run(source: &str, values: &[(&str, f64)]) -> (StepKey, StepPlan) {
        let script = Script::compile(source).unwrap_or_else(|e| panic!("{e}"));
        let values = script.values(values).unwrap_or_else(|e| panic!("{e}"));
        let program = StepProgram::Script(ScriptProgram::new(Arc::new(script), values));
        (StepKey::Pass, StepPlan::Run(Arc::new(program)))
    }

    fn grid() -> SdfGrid {
        SdfGrid {
            min: bevy::math::Vec3::ZERO,
            voxel_size: 0.1,
            resolution: bevy::math::UVec3::splat(100),
        }
    }

    const SHELL: &str = "override thickness: f32 = 1.0;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(d, -d - thickness); }";
    const OFFSET: &str = "override amount: f32 = 0.5;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }";
    const SHAPE: &str = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return length(p) - 1.0; }";

    fn reads(inside: f32, outside: f32) -> Reads {
        Reads { inside, outside }
    }

    fn band(inside: f32, outside: f32) -> MeshBand {
        MeshBand { inside, outside }
    }

    /// Each field holds values as far as the next step reads, and this adds up on the way back
    /// to the mesh. A step that makes a shape of its own needs nothing from the field before it.
    /// A step that is switched off passes on what the step after it needs.
    #[test]
    fn each_field_holds_as_far_as_the_step_after_reads() {
        let none = MeshBand::default();
        let (fields, mesh) = bands(
            &[run(SHAPE, &[]), run(SHELL, &[])],
            &[Reads::default(), reads(1.0, 0.0)],
        );
        assert_eq!(fields, [band(1.0, 0.0), none]);
        assert_eq!(mesh, none);

        let off = (StepKey::Pass, StepPlan::Pass);
        let (fields, mesh) = bands(
            &[run(OFFSET, &[]), off, run(SHELL, &[])],
            &[reads(0.0, 0.5), reads(1.0, 0.0)],
        );
        assert_eq!(fields, [band(1.0, 0.0), none, none]);
        assert_eq!(mesh, band(1.0, 1.5));

        // This step measures distances again from the surface, so the field before it does not
        // need to hold more than that.
        let true_distances = StepProgram::TrueDistances;
        let true_distances = (StepKey::Pass, StepPlan::Run(Arc::new(true_distances)));
        let (fields, mesh) = bands(
            &[run(OFFSET, &[]), true_distances, run(SHELL, &[])],
            &[reads(0.0, 0.5), Reads::default(), reads(1.0, 0.0)],
        );
        assert_eq!(fields, [none, band(1.0, 0.0), none]);
        assert_eq!(mesh, band(0.0, 0.5));

        // This is on a grid, and past the surface's band.
        let (_, mesh) = bands(&[run(SHELL, &[])], &[reads(2.0, 0.0)]);
        assert_eq!(
            mesh.on(&grid()),
            Band {
                inside: 23.0,
                outside: 3.0
            }
        );
    }

    /// The mesh is voxelized again if it needs a band that it does not hold, and the new band is
    /// rounded up to whole cells. It is also voxelized again if the band could be more than two
    /// cells smaller, but not if the difference is less.
    #[test]
    fn the_meshs_band_grows_at_once_and_shrinks_with_slack() {
        let grid = grid();
        let none = MeshBand::default();
        assert_eq!(wanted_mesh_band(none, &grid, none), None);
        // One voxel further in, at 0.1 per voxel, needs a whole cell.
        let grown = wanted_mesh_band(none, &grid, band(0.1, 0.0)).unwrap();
        assert!((grown.inside - 0.8).abs() < 1e-5, "{grown:?}");
        assert_eq!(grown.outside, 0.0);
        assert_eq!(wanted_mesh_band(grown, &grid, band(0.1, 0.0)), None);
        assert_eq!(wanted_mesh_band(grown, &grid, band(0.8, 0.0)), None);
        // Two cells smaller is within the slack.
        assert_eq!(wanted_mesh_band(grown, &grid, none), None);
        let deeper = wanted_mesh_band(grown, &grid, band(2.0, 0.0)).unwrap();
        assert!((deeper.inside - 2.4).abs() < 1e-5, "{deeper:?}");
        assert_eq!(wanted_mesh_band(deeper, &grid, none), Some(none));
    }
}
