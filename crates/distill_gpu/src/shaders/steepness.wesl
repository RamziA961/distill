// How steep a sparse field is at its surface: the most its value can change per voxel
// width there, which is 1 for a true distance and 2 for a field twice as steep. One
// invocation per voxel of the grid; only voxels beside a change of sign are measured,
// which lie in cells with bricks, so the others are passed over at their cell. That is where
// a march needs to trust the field's values. A voxelized mesh is exact there, and past the
// band about its surface is its coarse grid interpolated, which can overstate a distance
// near sharp features by a voxel or so: measured, that would make the march slow for the
// whole field.
//
// Two measures are taken at each voxel, and the larger kept:
//
// - The largest change to a neighbour along one axis. It catches a jump, however it lies.
// - The length of the gradient by central differences. Where the field slopes across the
//   axes, each axis sees only its share of the slope, up to √3 times less than the whole
//   of it, and the gradient's length sees all of it. Central differences, unlike forward
//   ones, do not add up across a ridge of a distance, where it changes direction, so a
//   true distance still measures about 1.
//
// Fields are stored as half floats, rounded by up to 1/2048 of each value. Far from the
// surface that is a good part of a voxel, enough to make a distance seem half as steep
// again, so each difference is taken less the most the rounding can have added to it. A
// march overstates its distances by no more than the rounding then, a small share of
// them, which a march can afford.

import package::sparse::{BRICK, EMPTY, cell_index_of, cells_of, field_at};
import package::sparse_field::{field_table, grid};

/// The steepness, as the bits of a float that is not negative, which order as the floats
/// do; cleared to zero, for none found yet.
@group(1) @binding(0)
var<storage, read_write> steepest: atomic<u32>;

var<workgroup> group_steepest: atomic<u32>;

// The bits of positive infinity: a float's bits at or past these are infinite or not a
// number.
const INFINITE_BITS: u32 = 0x7f800000u;

fn value_at(voxel: vec3<u32>) -> f32 {
    return field_at(voxel) * grid.voxel_size;
}

// Whether `id` lies in a cell with a brick, where any change of sign is.
fn in_brick(id: vec3<u32>) -> bool {
    let cells = cells_of(grid.resolution);
    return field_table[cell_index_of(id / BRICK, cells)] != EMPTY;
}

// The most that storing `value` as a half float can have moved it: `sdf_to_texel` rounds
// to nearest.
fn rounding(value: f32) -> f32 {
    return abs(value) / 2048.0;
}

// How much `a` and `b` differ, less what their rounding can account for.
fn difference(a: f32, b: f32) -> f32 {
    return max(abs(a - b) - rounding(a) - rounding(b), 0.0);
}

// Keeps `steepness` for the workgroup if it is a finite number.
fn keep(steepness: f32) {
    let bits = bitcast<u32>(steepness);
    if bits < INFINITE_BITS {
        atomicMax(&group_steepest, bits);
    }
}

// Whether the field changes sign at voxel `id` or between it and a neighbour: the voxels
// about the surface, where the field is held exactly; see the top of this file.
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
