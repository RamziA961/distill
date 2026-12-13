// The field the raymarcher draws: its texture and grid, how steep it is, sampled linearly,
// and its surface normal from a smooth fit to it. Everything is in the grid's space.

import distill::common_types::{SdfGrid, sdf_from_texel};

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var sdf_texture: texture_3d<f32>;

@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var sdf_sampler: sampler;

@group(constants::MATERIAL_BIND_GROUP) @binding(102)
var<uniform> grid: SdfGrid;

// How much steeper than a distance the field is, 1 or more: its values overstate how far
// the surface is by up to this much, so a march divides its steps by it.
@group(constants::MATERIAL_BIND_GROUP) @binding(108)
var<uniform> steepness: f32;

// The grid's size along each axis, in its own units.
fn grid_extent() -> vec3<f32> {
    return grid.voxel_size * vec3<f32>(grid.resolution);
}

// The field at `p`, in the grid's space. Outside the grid the sampler clamps to the edge.
fn sdf(p: vec3<f32>) -> f32 {
    let uvw = (p - grid.min) / grid_extent();
    return sdf_from_texel(textureSampleLevel(sdf_texture, sdf_sampler, uvw, 0.0).r, grid);
}

// Outward surface normal at `p` in the grid's space: the direction of steepest rise of the
// field filtered with a cubic B-spline rather than linearly. That field is smooth, so its
// gradient has no facets at voxel boundaries, and the gradient is taken exactly, not by
// differences.
//
// Along each axis the filter weighs the four voxels around `p` by the B-spline's weights,
// or for the gradient's component along that axis by their derivatives. Each pair of
// neighbouring weights has one sign, so one linear sample placed between the two voxels
// blends them in the right proportion, and each component is eight samples, one per
// corner of a 2x2x2 block of pairs.
fn sdf_normal(p: vec3<f32>) -> vec3<f32> {
    let resolution = vec3<f32>(grid.resolution);
    // In voxels, with voxel k's centre at k.
    let coord = (p - grid.min) / grid.voxel_size - 0.5;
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
    // Each pair's total weight, and where to sample between voxels i - 1 and i and between
    // i + 1 and i + 2, in texture coordinates. The derivatives' pairs total -1/2 to -3/4 and
    // the opposite, never zero.
    let g = array<vec3<f32>, 2>(w0 + w1, w2 + w3);
    let c = array<vec3<f32>, 2>(
        (i - 0.5 + w1 / g[0]) / resolution,
        (i + 1.5 + w3 / g[1]) / resolution,
    );
    let dg = array<vec3<f32>, 2>(dw0 + dw1, dw2 + dw3);
    let dc = array<vec3<f32>, 2>(
        (i - 0.5 + dw1 / dg[0]) / resolution,
        (i + 1.5 + dw3 / dg[1]) / resolution,
    );

    var gradient = vec3<f32>(0.0);
    for (var axis = 0u; axis < 3u; axis++) {
        let along = vec3<bool>(axis == 0u, axis == 1u, axis == 2u);
        var total = 0.0;
        for (var corner = 0u; corner < 8u; corner++) {
            let high = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
            let uvw = select(
                vec3<f32>(c[high.x].x, c[high.y].y, c[high.z].z),
                vec3<f32>(dc[high.x].x, dc[high.y].y, dc[high.z].z),
                along,
            );
            let weight = select(
                vec3<f32>(g[high.x].x, g[high.y].y, g[high.z].z),
                vec3<f32>(dg[high.x].x, dg[high.y].y, dg[high.z].z),
                along,
            );
            total += weight.x * weight.y * weight.z
                * textureSampleLevel(sdf_texture, sdf_sampler, uvw, 0.0).r;
        }
        gradient[axis] = total;
    }
    return normalize(gradient);
}
