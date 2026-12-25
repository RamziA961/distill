//! How far from its surface each field holds its values in bricks: as far as the step after
//! it is measured to read, worked out from the result back to the voxelized mesh.

use std::{borrow::Borrow, sync::Arc};

use distill_core::SdfGrid;
use distill_gpu::Reads;

use super::{
    reads::StepReads,
    wanted::{StepKey, StepPlan, Wanted},
};
use crate::{MeshBand, VoxelizedSdf, steps::StepProgram};

/// How much further from its surface than the band every field holds each step's output
/// holds its values in bricks, by step, and the voxelized mesh, as [`program_bands`] says of
/// those that run. The rest hold no output of their own.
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

/// How much further from its surface than the band every field holds the output of each of
/// `programs`, the steps that run, in order, holds its values in bricks, and the voxelized
/// mesh, in model units, given how far each reads past its output's band. From the
/// result back: the result holds only the surface's band, and each field as far as the
/// step after it reads, which is where its output's band is and as far again as it reads
/// past that. A step that reads its input at the surface alone, or not at all, asks no more
/// of it.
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

/// How far each step of `wanted` that runs reads past its output's band, as `reads` knows
/// it for these steps.
pub(super) fn reads_of(reads: &mut StepReads, wanted: &Wanted) -> Vec<Reads> {
    reads.set_steps(wanted.fingerprint(), wanted.programs().count());
    reads.reads()
}

/// Voxels by which the voxelized mesh's band may hold more than its first step reads
/// before it is voxelized again to hold less: two cells, so a value dragged back and
/// forth does not voxelize it on every change.
const BAND_SLACK: f32 = 2.0 * distill_core::BRICK as f32;

/// The band a voxelized mesh on `grid` holding `held` should hold for its first step to
/// read `wanted`, if it should change: when it holds less, or more than [`BAND_SLACK`]
/// more. Rounded up to whole cells, which bricks are given by.
fn wanted_mesh_band(held: MeshBand, grid: &SdfGrid, wanted: MeshBand) -> Option<MeshBand> {
    let voxels = |units: f32| units.max(0.0) / grid.voxel_size;
    // Within a hundredth of a voxel, as a band rounded to cells comes back from voxels.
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

/// The band to voxelize a mesh with for its first step to read `wanted`, given how it is
/// `voxelized` now: as it is, if that does.
pub(super) fn band_to_hold(voxelized: Option<&VoxelizedSdf>, wanted: MeshBand) -> MeshBand {
    voxelized.map_or(wanted, |voxelized| {
        let held = voxelized.band;
        wanted_mesh_band(held, &voxelized.grid, wanted).unwrap_or(held)
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use distill_core::object::Operation;
    use distill_gpu::{Band, Script};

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

    /// Each field holds as far as the step after it reads, adding up back to the mesh; a
    /// step that makes a shape of its own asks nothing of the field before it, and a step
    /// switched off passes on what the step after asks.
    #[test]
    fn each_field_holds_as_far_as_the_step_after_reads() {
        let none = MeshBand::default();
        let (fields, mesh) = bands(
            &[run(SHAPE, &[]), run(SHELL, &[])],
            &[Reads::default(), reads(1.0, 0.0)],
        );
        assert_eq!(fields, [band(1.0, 0.0), none]);
        assert_eq!(mesh, none);

        let off = (StepKey::Pass, StepPlan::Pass(None));
        let (fields, mesh) = bands(
            &[run(OFFSET, &[]), off, run(SHELL, &[])],
            &[reads(0.0, 0.5), reads(1.0, 0.0)],
        );
        assert_eq!(fields, [band(1.0, 0.0), none, none]);
        assert_eq!(mesh, band(1.0, 1.5));

        // Measured again from the surface, the field before need hold no more than that.
        let true_distances = StepProgram::BuiltIn(Operation::TrueDistances);
        let true_distances = (StepKey::Pass, StepPlan::Run(Arc::new(true_distances)));
        let (fields, mesh) = bands(
            &[run(OFFSET, &[]), true_distances, run(SHELL, &[])],
            &[reads(0.0, 0.5), Reads::default(), reads(1.0, 0.0)],
        );
        assert_eq!(fields, [none, band(1.0, 0.0), none]);
        assert_eq!(mesh, band(0.0, 0.5));

        // On a grid, past the surface's band.
        let (_, mesh) = bands(&[run(SHELL, &[])], &[reads(2.0, 0.0)]);
        assert_eq!(
            mesh.on(&grid()),
            Band {
                inside: 23.0,
                outside: 3.0
            }
        );
    }

    /// The mesh is voxelized again for a band it does not hold, rounded up to whole cells,
    /// and for one more than two cells shallower than it holds, not for one a little less.
    #[test]
    fn the_meshs_band_grows_at_once_and_shrinks_with_slack() {
        let grid = grid();
        let none = MeshBand::default();
        assert_eq!(wanted_mesh_band(none, &grid, none), None);
        // A voxel in, at 0.1 a voxel: a cell.
        let grown = wanted_mesh_band(none, &grid, band(0.1, 0.0)).unwrap();
        assert!((grown.inside - 0.8).abs() < 1e-5, "{grown:?}");
        assert_eq!(grown.outside, 0.0);
        assert_eq!(wanted_mesh_band(grown, &grid, band(0.1, 0.0)), None);
        assert_eq!(wanted_mesh_band(grown, &grid, band(0.8, 0.0)), None);
        // Two cells shallower is within the slack.
        assert_eq!(wanted_mesh_band(grown, &grid, none), None);
        let deeper = wanted_mesh_band(grown, &grid, band(2.0, 0.0)).unwrap();
        assert!((deeper.inside - 2.4).abs() < 1e-5, "{deeper:?}");
        assert_eq!(wanted_mesh_band(deeper, &grid, none), Some(none));
    }
}
