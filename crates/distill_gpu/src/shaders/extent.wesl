// Where a field of corners alone reaches, from its cells' corners: the lowest value on
// each of the grid's six faces, and the box of the corners inside the solid and of where
// its surface crosses the edges between corners. A rough look at a pipeline's result over
// a large grid, to fit the grid it runs on.
//
// Where an edge's two corners lie on either side of the surface, the surface crosses it
// where the line between their values passes zero. That holds for a field of any
// steepness, and places a flat surface exactly; a curved one bulging between edges lies a
// little past the crossings, and detail finer than a cell can lie between corners unseen.

import package::faces::order_key;
import package::sparse::{BRICK, cells_of, corner_index_of, corner_voxel_of};
import package::sparse_field::{field_coarse, grid};

/// What the pass finds, in a buffer cleared to zero, which stands for nothing found yet.
struct Found {
    /// Each face's lowest corner value, in the order -x, +x, -y, +y, -z, +z, as
    /// `order_key` (in `faces.wesl`), complemented so that the lowest value is the largest.
    lowest: array<atomic<u32>, 6>,
    /// The box's lowest point along each axis, in voxels (a voxel's centre at its index),
    /// as `order_key`, complemented so that the lowest is the largest.
    low: array<atomic<u32>, 3>,
    /// The box's highest point along each axis, in voxels, as `order_key`.
    high: array<atomic<u32>, 3>,
    /// The same of the box of the corners near a surface: within half a cell's diagonal,
    /// so that a part no corner is inside may lie beside them.
    near_low: array<atomic<u32>, 3>,
    near_high: array<atomic<u32>, 3>,
}

/// Half a cell's diagonal, in voxels: no point is further from its cell's nearest corner.
const HALF_DIAGONAL: f32 = 0.5 * sqrt(3.0) * f32(BRICK);

@group(1) @binding(0)
var<storage, read_write> found: Found;

// The box of the workgroup's points, kept as `Found` keeps it, so that each workgroup
// touches the buffer once rather than each corner.
var<workgroup> group_low: array<atomic<u32>, 3>;
var<workgroup> group_high: array<atomic<u32>, 3>;
var<workgroup> group_near_low: array<atomic<u32>, 3>;
var<workgroup> group_near_high: array<atomic<u32>, 3>;

/// Adds `point`, in voxels, to the workgroup's box.
fn include(point: vec3<f32>) {
    for (var axis = 0u; axis < 3u; axis++) {
        atomicMax(&group_low[axis], ~order_key(point[axis]));
        atomicMax(&group_high[axis], order_key(point[axis]));
    }
}

// One invocation per corner of the grid's cells, which looks at the edges from it to the
// next corner along each axis.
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
