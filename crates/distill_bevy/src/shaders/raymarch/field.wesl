// The field that the raymarcher draws. This module provides its values with linear sampling, its
// steepness, and its surface normal, taken from a smooth version of the field. It reads the
// sparse field that the material binds, through distill's `sparse` module. Everything is in the
// grid's space.

import distill::sparse::{
    BRICK, EMPTY, LEAKED, NOT_WHOLE, cell_index_of, cells_of, field_sample, last_sample_cell,
    sample_cell,
};
import distill::sparse_field::{field_counter, field_table, grid};

// How much steeper than a distance the field is: 1 or more. The field's values can be too large
// by up to this factor, so a march divides its steps by it.
@group(constants::MATERIAL_BIND_GROUP) @binding(108)
var<uniform> steepness: f32;

// The grid's size along each axis, in its own units.
fn grid_extent() -> vec3<f32> {
    return grid.voxel_size * vec3<f32>(grid.resolution);
}

// Converts `p`, in the grid's space, to voxels. The centre of voxel k is at k.
fn voxel_coord(p: vec3<f32>) -> vec3<f32> {
    return (p - grid.min) / grid.voxel_size - 0.5;
}

// The field at `p`, in the grid's space. Outside the grid, it is the value at the nearest edge.
fn sdf(p: vec3<f32>) -> f32 {
    return field_sample(voxel_coord(p)) * grid.voxel_size;
}

// How far to go past a cell's far side, in voxels, so that a ray that leaves a cell is in the
// next one.
const PAST_CELL_VOXELS: f32 = 0.01;

// Where the ray from `origin` along `dir` leaves the cell that it is in at `t`, if that cell has
// no brick. Otherwise returns `t` itself.
//
// Any cell that the surface might come near has a brick, so there is no surface in a cell
// without one. The ray can cross it in a single step, whatever its interpolated values say. This
// does not hold if the field is not whole, or if it leaked. The step that wrote it then ran out
// of bricks, or its surface reached past them, so the surface may lie in a cell without one. In
// that case this also returns `t`, and the ray is marched by the field's values.
//
// The cell is the one that `field_sample` reads at that point. Cell k covers voxels 8k to 8k +
// 8, and the first and the last cell reach to the faces of the grid.
fn far_cell_exit(origin: vec3<f32>, dir: vec3<f32>, t: f32) -> f32 {
    if ((field_counter[1] & (NOT_WHOLE | LEAKED)) != 0u) {
        return t;
    }
    let resolution = grid.resolution;
    let cell = sample_cell(voxel_coord(origin + dir * t), resolution);
    if (field_table[cell_index_of(cell, cells_of(resolution))] != EMPTY) {
        return t;
    }
    // The cell's box in the grid's space. The first and last cells reach to the grid's faces.
    var lo = grid.min + (vec3<f32>(cell * BRICK) + 0.5) * grid.voxel_size;
    var hi = lo + f32(BRICK) * grid.voxel_size;
    lo = select(lo, grid.min, cell == vec3<u32>(0u));
    hi = select(hi, grid.min + grid_extent(), cell >= last_sample_cell(resolution));
    let toward = select(lo, hi, dir > vec3<f32>(0.0));
    // If the ray does not move along an axis, it never leaves through the faces on that axis.
    let across = select(
        vec3<f32>(3.4e38),
        (toward - origin) / dir,
        abs(dir) > vec3<f32>(1e-12),
    );
    let exit = min(across.x, min(across.y, across.z));
    return max(exit, t) + PAST_CELL_VOXELS * grid.voxel_size;
}

// The outward surface normal at `p`, in the grid's space. This is the direction in which the
// field rises most steeply. Here, the field is filtered with a cubic B-spline instead of
// linearly. The filtered field is smooth, so its gradient shows no facets at the edges of
// voxels. The gradient is computed exactly, and not from differences.
//
// Along each axis, the filter combines the four voxels around `p`, using the weights of the
// B-spline. For the gradient's component along that axis, it uses the derivatives of those
// weights. Two neighbouring weights always have the same sign, so a single linear sample at the
// right place between the two voxels combines them in the right proportion. Each component then
// takes eight samples, one for each corner of a 2x2x2 block of such pairs. Each sample lies
// within a single brick. Near the surface, all the voxels that the filter reaches are within
// bricks.
fn sdf_normal(p: vec3<f32>) -> vec3<f32> {
    let coord = voxel_coord(p);
    let i = floor(coord);
    let f = coord - i;
    let f2 = f * f;
    let f3 = f2 * f;
    // The B-spline's weights for voxels i - 1 to i + 2, and their derivatives.
    let w0 = (1.0 - 3.0 * f + 3.0 * f2 - f3) / 6.0;
    let w1 = (4.0 - 6.0 * f2 + 3.0 * f3) / 6.0;
    let w2 = (1.0 + 3.0 * f + 3.0 * f2 - 3.0 * f3) / 6.0;
    let w3 = f3 / 6.0;
    let dw0 = -0.5 * (1.0 - f) * (1.0 - f);
    let dw1 = 0.5 * f * (3.0 * f - 4.0);
    let dw2 = 0.5 * (1.0 + 3.0 * f) * (1.0 - f);
    let dw3 = 0.5 * f2;
    // The total weight of each pair, and where to sample: between voxels i - 1 and i, and
    // between i + 1 and i + 2, in voxels. The totals for the derivatives are -1/2 to -3/4 and
    // the opposite, and never zero.
    let g = array<vec3<f32>, 2>(w0 + w1, w2 + w3);
    let c = array<vec3<f32>, 2>(i - 1.0 + w1 / g[0], i + 1.0 + w3 / g[1]);
    let dg = array<vec3<f32>, 2>(dw0 + dw1, dw2 + dw3);
    let dc = array<vec3<f32>, 2>(i - 1.0 + dw1 / dg[0], i + 1.0 + dw3 / dg[1]);

    var gradient = vec3<f32>(0.0);
    for (var axis = 0u; axis < 3u; axis++) {
        let along = vec3<bool>(axis == 0u, axis == 1u, axis == 2u);
        var total = 0.0;
        for (var corner = 0u; corner < 8u; corner++) {
            let high = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
            let at = select(
                vec3<f32>(c[high.x].x, c[high.y].y, c[high.z].z),
                vec3<f32>(dc[high.x].x, dc[high.y].y, dc[high.z].z),
                along,
            );
            let weight = select(
                vec3<f32>(g[high.x].x, g[high.y].y, g[high.z].z),
                vec3<f32>(dg[high.x].x, dg[high.y].y, dg[high.z].z),
                along,
            );
            total += weight.x * weight.y * weight.z * field_sample(at);
        }
        gradient[axis] = total;
    }
    return normalize(gradient);
}
