// Measures how steep a field is at its surface. `distill_gpu::SteepnessCheck` runs this, so that
// the preview knows how far it can trust the field's values.
//
// The steepness is the most that the value can change over the width of a voxel. It is 1 for a true
// distance, and 2 for a field twice as steep. To draw a field, the preview moves along each ray by
// the distance that the field gives. In a field that is too steep, that distance is too long, and
// the ray could jump through the surface.
//
// Only voxels next to the surface are measured, because that is where the exact distance matters.
// The values further away are interpolated, and can overstate a distance by about a voxel near
// sharp features. Measuring those too would slow down the drawing of the whole field.
//
// Two measures are taken at each voxel, and the larger one is kept:
//
// - The largest change to a neighbour along one axis. This catches a jump in any direction.
// - The length of the gradient from central differences. If the field slopes diagonally, each axis
//   only shows a part of the slope, which can be up to √3 times less than all of it. The gradient's
//   length shows all of it. Central differences are used because forward differences add up across
//   a ridge, where a distance changes direction. With central differences, a true distance still
//   measures about 1.
//
// Fields are stored as half floats, so each value may be off by up to 1/2048 of itself. Far from
// the surface, that is a large part of a voxel, enough to make a distance seem half as steep again.
// The most that rounding can have added is therefore subtracted from each difference. A ray may
// then move too far by the rounding error, but that is a small share of the distance, and does no
// harm.

import package::sparse::{BRICK, EMPTY, cell_index_of, cells_of, field_at};
import package::sparse_field::{field_table, grid};

/// The steepness, stored as the bits of a float. As it is never negative, the bits sort in the
/// same order as the floats. It is first cleared to zero, which means that nothing has been
/// found yet.
@group(1) @binding(0)
var<storage, read_write> steepest: atomic<u32>;

var<workgroup> group_steepest: atomic<u32>;

// The bits of positive infinity. A float whose bits are equal to or above these is infinite or
// not a number.
const INFINITE_BITS: u32 = 0x7f800000u;

fn value_at(voxel: vec3<u32>) -> f32 {
    return field_at(voxel) * grid.voxel_size;
}

// Whether `id` lies in a cell with a brick. Every change of sign is in such a cell.
fn in_brick(id: vec3<u32>) -> bool {
    let cells = cells_of(grid.resolution);
    return field_table[cell_index_of(id / BRICK, cells)] != EMPTY;
}

// The most by which storing `value` as a half float can have changed it, given that
// `sdf_to_texel` rounds to the nearest.
fn rounding(value: f32) -> f32 {
    return abs(value) / 2048.0;
}

// The difference between `a` and `b`, minus what rounding can account for.
fn difference(a: f32, b: f32) -> f32 {
    return max(abs(a - b) - rounding(a) - rounding(b), 0.0);
}

// Records `steepness` for the workgroup, if it is a finite number.
fn keep(steepness: f32) {
    let bits = bitcast<u32>(steepness);
    if bits < INFINITE_BITS {
        atomicMax(&group_steepest, bits);
    }
}

// Whether the field changes sign at voxel `id`, or between it and a neighbour. These are the
// voxels around the surface, where the field's values are exact: see the top of this file.
fn at_surface(id: vec3<u32>) -> bool {
    let inside = value_at(id) < 0.0;
    for (var axis = 0u; axis < 3u; axis++) {
        for (var side = 0u; side < 2u; side++) {
            var next = id;
            if side == 1u {
                next[axis] += 1u;
                if next[axis] >= grid.resolution[axis] {
                    continue;
                }
            } else {
                if id[axis] == 0u {
                    continue;
                }
                next[axis] -= 1u;
            }
            if (value_at(next) < 0.0) != inside {
                return true;
            }
        }
    }
    return false;
}

@compute @workgroup_size(4, 4, 4)
fn main(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
) {
    if local == 0u {
        atomicStore(&group_steepest, 0u);
    }
    workgroupBarrier();
    if all(id < grid.resolution) && in_brick(id) && at_surface(id) {
        let here = value_at(id);
        var gradient = vec3<f32>(0.0);
        var central = true;
        for (var axis = 0u; axis < 3u; axis++) {
            var next = id;
            next[axis] += 1u;
            if next[axis] < grid.resolution[axis] {
                keep(difference(value_at(next), here) / grid.voxel_size);
            }
            if id[axis] > 0u && next[axis] < grid.resolution[axis] {
                var previous = id;
                previous[axis] -= 1u;
                gradient[axis] = difference(value_at(next), value_at(previous)) / 2.0;
            } else {
                central = false;
            }
        }
        if central {
            keep(length(gradient) / grid.voxel_size);
        }
    }
    workgroupBarrier();
    if local == 0u {
        atomicMax(&steepest, atomicLoad(&group_steepest));
    }
}
