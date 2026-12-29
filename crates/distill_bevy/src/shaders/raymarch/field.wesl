// The field that the raymarcher draws. This module provides its values with linear sampling, its
// steepness, and its surface normal, taken from a smooth version of the field. It reads the
// sparse field that the material binds, through distill's `sparse` module. Points are in
// the grid's space, or in voxels where it says so.

import distill::sparse::{
    BRICK, Cell, EMPTY, LEAKED, NOT_WHOLE, cell_around, last_sample_cell, value_in,
};
import distill::sparse_field::{field_counter, grid};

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

// The field at `at`, both in voxels. Outside the grid, it is the value at the nearest edge.
fn field_value(at: vec3<f32>) -> f32 {
    return value_in(cell_around(at), at);
}

// The part of a ray that is in one cell. Finding a cell takes a good part of the time of a sample,
// and a ray takes several samples in most cells, so a march only finds each cell once.
struct CellOnRay {
    cell: Cell,
    // Where the ray leaves the cell.
    t_exit: f32,
    // Whether the surface cannot be in the cell. The ray can then cross it in a single step,
    // whatever its interpolated values say, because any cell that the surface might come near has a
    // brick.
    //
    // This does not hold if the field is not whole, or if it leaked. The step that wrote it then ran
    // out of bricks, or its surface reached past them, so the surface may lie in a cell without one.
    // No cell is then clear, and the ray is marched by the field's values.
    is_clear: bool,
}

// Finds the cell that a ray is in, and where the ray leaves it. The ray starts at `origin`, goes along
// `dir`, and has come as far as `t`, all in voxels. Along each axis, cell k covers voxels 8k to
// 8k + 8. The first and the last cell reach a little further, to the faces of the grid.
fn cell_on_ray(origin: vec3<f32>, dir: vec3<f32>, t: f32) -> CellOnRay {
    let cell = cell_around(origin + dir * t);
    let start = vec3<f32>(cell.index * BRICK);
    let lo = select(start, vec3<f32>(-0.5), cell.index == vec3<u32>(0u));
    let hi = select(
        start + f32(BRICK),
        vec3<f32>(grid.resolution) - 0.5,
        cell.index >= last_sample_cell(grid.resolution),
    );
    let toward = select(lo, hi, dir > vec3<f32>(0.0));
    // If the ray does not move along an axis, it never leaves through the faces on that axis.
    let across = select(
        vec3<f32>(3.4e38),
        (toward - origin) / dir,
        abs(dir) > vec3<f32>(1e-12),
    );
    let t_exit = max(t, min(across.x, min(across.y, across.z)));
    let is_sound = (field_counter[1] & (NOT_WHOLE | LEAKED)) == 0u;
    return CellOnRay(cell, t_exit, is_sound && cell.slot == EMPTY);
}

// How far to go past a cell's far side, in voxels, so that a ray that crosses a cell is in the next
// one.
const PAST_CELL: f32 = 0.01;

// The outward surface normal at `p`, in the grid's space. This is the direction in which the
// field rises most steeply. Here, the field is filtered with a cubic B-spline instead of
// linearly. The filtered field is smooth, so its gradient shows no facets at the edges of
// voxels. The gradient is computed exactly, and not from differences.
//
// Along each axis, the filter combines the four voxels around `p`, using the weights of the
// B-spline. For the gradient's component along that axis, it uses the derivatives of those
// weights. Two neighbouring weights always have the same sign, so a single linear sample at the
// right place between the two voxels combines them in the right proportion. Each component then
// takes eight samples, one for each corner of a 2x2x2 block of such pairs. The three samples at a
// corner lie between the same voxels, and so in the same cell. Near the surface, all the voxels
// that the filter reaches are within bricks.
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
    for (var corner = 0u; corner < 8u; corner++) {
        let high = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
        // The middle of the voxels of this corner's pairs.
        let cell = cell_around(i - 0.5 + 2.0 * vec3<f32>(high));
        let at = vec3<f32>(c[high.x].x, c[high.y].y, c[high.z].z);
        let d_at = vec3<f32>(dc[high.x].x, dc[high.y].y, dc[high.z].z);
        let w = vec3<f32>(g[high.x].x, g[high.y].y, g[high.z].z);
        let dw = vec3<f32>(dg[high.x].x, dg[high.y].y, dg[high.z].z);
        gradient += vec3<f32>(
            dw.x * w.y * w.z * value_in(cell, vec3<f32>(d_at.x, at.y, at.z)),
            w.x * dw.y * w.z * value_in(cell, vec3<f32>(at.x, d_at.y, at.z)),
            w.x * w.y * dw.z * value_in(cell, vec3<f32>(at.x, at.y, d_at.z)),
        );
    }
    return normalize(gradient);
}
