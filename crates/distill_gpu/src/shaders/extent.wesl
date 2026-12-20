// Where a field of corners alone reaches, from its cells' corners: the lowest value on
// each of the grid's six faces, the box of corners inside the solid, and the box of
// corners near enough to the surface that the cells around them may hold some of it. A
// rough look at a pipeline's result over a large grid, to fit the grid it runs on.

import package::sparse::{BRICK, cells_of, corner_index_of};
import package::sparse_field::{field_coarse, grid};

/// What the pass finds, in a buffer cleared to zero, which stands for nothing found yet.
struct Found {
    /// Each face's lowest corner value, in the order -x, +x, -y, +y, -z, +z, as
    /// `order_key`, complemented so that the lowest value is the largest.
    lowest: array<atomic<u32>, 6>,
    /// The lowest index of a corner inside along each axis, complemented so that the
    /// lowest is the largest.
    solid_min: array<atomic<u32>, 3>,
    /// The highest index of a corner inside along each axis, plus one.
    solid_max: array<atomic<u32>, 3>,
    /// As `solid_min`, of the corners within `NEAR` voxels of the surface or inside.
    near_min: array<atomic<u32>, 3>,
    /// As `solid_max`, of the corners within `NEAR` voxels of the surface or inside.
    near_max: array<atomic<u32>, 3>,
}

@group(1) @binding(0)
var<storage, read_write> found: Found;

// Half a cell's diagonal, in voxels: every point of a cell is at most this far from one
// of its corners, so a field as steep as a distance that is negative somewhere in a cell is
// below it at a corner. Same as `NEAR_VOXELS` in `extent.rs`.
const NEAR: f32 = 0.8660254 * f32(BRICK);

/// `value`'s bits, reordered so that unsigned integers sort as the floats do. Same as
/// `order_key` in `faces.wesl`.
fn order_key(value: f32) -> u32 {
    let bits = bitcast<u32>(value);
    if (bits & 0x80000000u) != 0u {
        return ~bits;
    }
    return bits | 0x80000000u;
}

// The boxes of the workgroup's corners, kept as `Found` keeps them, so that each workgroup
// touches the buffer once rather than each corner.
var<workgroup> group_solid_min: array<atomic<u32>, 3>;
var<workgroup> group_solid_max: array<atomic<u32>, 3>;
var<workgroup> group_near_min: array<atomic<u32>, 3>;
var<workgroup> group_near_max: array<atomic<u32>, 3>;

// One invocation per corner of the grid's cells.
@compute @workgroup_size(4, 4, 4)
fn extent(
    @builtin(global_invocation_id) corner: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
) {
    if local < 3u {
        atomicStore(&group_solid_min[local], 0u);
        atomicStore(&group_solid_max[local], 0u);
        atomicStore(&group_near_min[local], 0u);
        atomicStore(&group_near_max[local], 0u);
    }
    workgroupBarrier();
    let cells = cells_of(grid.resolution);
    if all(corner <= cells) {
        let value = field_coarse[corner_index_of(corner, cells)];
        for (var axis = 0u; axis < 3u; axis++) {
            if corner[axis] == 0u {
                atomicMax(&found.lowest[2u * axis], ~order_key(value * grid.voxel_size));
            }
            if corner[axis] == cells[axis] {
                atomicMax(&found.lowest[2u * axis + 1u], ~order_key(value * grid.voxel_size));
            }
            if value < 0.0 {
                atomicMax(&group_solid_min[axis], ~corner[axis]);
                atomicMax(&group_solid_max[axis], corner[axis] + 1u);
            }
            if value < NEAR {
                atomicMax(&group_near_min[axis], ~corner[axis]);
                atomicMax(&group_near_max[axis], corner[axis] + 1u);
            }
        }
    }
    workgroupBarrier();
    if local < 3u {
        let solid = atomicLoad(&group_solid_max[local]);
        if solid != 0u {
            atomicMax(&found.solid_min[local], atomicLoad(&group_solid_min[local]));
            atomicMax(&found.solid_max[local], solid);
        }
        let near = atomicLoad(&group_near_max[local]);
        if near != 0u {
            atomicMax(&found.near_min[local], atomicLoad(&group_near_min[local]));
            atomicMax(&found.near_max[local], near);
        }
    }
}
