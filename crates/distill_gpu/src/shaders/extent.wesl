// Finds how far a field reaches, from only the corners of its cells. `distill_gpu::ExtentCheck`
// runs this in a rough look, to choose a grid that a pipeline's result fits in.
//
// It finds:
//
// - the lowest value on each of the grid's six faces, which is negative if the solid is cut off
//   there
// - the box around the corners inside the solid, and around the points where the surface crosses an
//   edge between two corners
//
// If the two corners of an edge lie on different sides of the surface, the crossing is where a
// straight line between their values passes zero. This works for a field of any steepness, and
// places a flat surface exactly. A curved surface that bulges between edges can reach slightly past
// the crossings, and detail finer than a cell can lie unseen between corners.

import package::faces::order_key;
import package::sparse::{BRICK, cells_of, corner_index_of, corner_voxel_of};
import package::sparse_field::{field_coarse, grid};

/// What the pass finds. The buffer is first cleared to zero, which means that nothing has been
/// found yet.
struct Found {
    /// The lowest corner value on each face, in the order -x, +x, -y, +y, -z, +z. The values are
    /// stored as `order_key` (in `faces.wesl`) with all bits inverted, so that the lowest value
    /// has the largest number.
    lowest: array<atomic<u32>, 6>,
    /// The lowest point of the box along each axis, in voxels. A voxel's index is the position
    /// of its centre. Stored as inverted `order_key`s, so that the lowest has the largest
    /// number.
    low: array<atomic<u32>, 3>,
    /// The highest point of the box along each axis, in voxels, stored as `order_key`s.
    high: array<atomic<u32>, 3>,
    /// The lowest and highest points of a second box, stored in the same way. This one is around
    /// the corners that are within half a cell's diagonal of a surface, as there may be a part
    /// of the solid beside them that contains no corner.
    near_low: array<atomic<u32>, 3>,
    near_high: array<atomic<u32>, 3>,
}

/// Half a cell's diagonal, in voxels. No point is further than this from the nearest corner of
/// its cell.
const HALF_DIAGONAL: f32 = 0.5 * sqrt(3.0) * f32(BRICK);

@group(1) @binding(0)
var<storage, read_write> found: Found;

// The box of the points that this workgroup finds, stored in the same way as in `Found`. With
// this, each workgroup writes to the buffer once, instead of once for each corner.
var<workgroup> group_low: array<atomic<u32>, 3>;
var<workgroup> group_high: array<atomic<u32>, 3>;
var<workgroup> group_near_low: array<atomic<u32>, 3>;
var<workgroup> group_near_high: array<atomic<u32>, 3>;

/// Extends the workgroup's box to include `point`, which is in voxels.
fn include(point: vec3<f32>) {
    for (var axis = 0u; axis < 3u; axis++) {
        atomicMax(&group_low[axis], ~order_key(point[axis]));
        atomicMax(&group_high[axis], order_key(point[axis]));
    }
}

// There is one invocation for each corner of the grid's cells. It looks at the edges from that
// corner to the next one along each axis.
@compute @workgroup_size(4, 4, 4)
fn extent(
    @builtin(global_invocation_id) corner: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
) {
    if local < 3u {
        atomicStore(&group_low[local], 0u);
        atomicStore(&group_high[local], 0u);
        atomicStore(&group_near_low[local], 0u);
        atomicStore(&group_near_high[local], 0u);
    }
    workgroupBarrier();
    let cells = cells_of(grid.resolution);
    if all(corner <= cells) {
        let value = field_coarse[corner_index_of(corner, cells)];
        let at = vec3<f32>(corner_voxel_of(corner, grid.resolution));
        if value < 0.0 {
            include(at);
        }
        if value < HALF_DIAGONAL {
            for (var axis = 0u; axis < 3u; axis++) {
                atomicMax(&group_near_low[axis], ~order_key(at[axis]));
                atomicMax(&group_near_high[axis], order_key(at[axis]));
            }
        }
        for (var axis = 0u; axis < 3u; axis++) {
            if corner[axis] == 0u {
                atomicMax(&found.lowest[2u * axis], ~order_key(value * grid.voxel_size));
            }
            if corner[axis] == cells[axis] {
                atomicMax(&found.lowest[2u * axis + 1u], ~order_key(value * grid.voxel_size));
                continue;
            }
            var next = corner;
            next[axis] += 1u;
            let across = field_coarse[corner_index_of(next, cells)];
            if (value < 0.0) != (across < 0.0) {
                let t = value / (value - across);
                var crossing = at;
                crossing[axis] = mix(at[axis], f32(corner_voxel_of(next, grid.resolution)[axis]), t);
                include(crossing);
            }
        }
    }
    workgroupBarrier();
    if local < 3u {
        let high = atomicLoad(&group_high[local]);
        if high != 0u {
            atomicMax(&found.low[local], atomicLoad(&group_low[local]));
            atomicMax(&found.high[local], high);
        }
        let near_high = atomicLoad(&group_near_high[local]);
        if near_high != 0u {
            atomicMax(&found.near_low[local], atomicLoad(&group_near_low[local]));
            atomicMax(&found.near_high[local], near_high);
        }
    }
}
