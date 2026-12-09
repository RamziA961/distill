// The field the raymarcher draws: its texture and grid, sampled linearly or smoothly, and
// its surface normal. Everything is in the grid's space.

import distill::common_types::SdfGrid;

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var sdf_texture: texture_3d<f32>;

@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var sdf_sampler: sampler;

@group(constants::MATERIAL_BIND_GROUP) @binding(102)
var<uniform> grid: SdfGrid;

fn grid_side() -> f32 {
    return grid.voxel_size * f32(grid.resolution);
}

// The field at `p`, in the grid's space. Outside the grid the sampler clamps to the edge.
fn sdf(p: vec3<f32>) -> f32 {
    let uvw = (p - grid.min) / grid_side();
    return textureSampleLevel(sdf_texture, sdf_sampler, uvw, 0.0).r;
}

// The field at `p` filtered with a cubic B-spline rather than linearly: smooth, so its
// gradient has no facets at voxel boundaries. Eight linear samples, each placed between two
// voxels so the hardware blends them in the right proportion.
fn sdf_smooth(p: vec3<f32>) -> f32 {
    let resolution = f32(grid.resolution);
    // In voxels, with voxel k's centre at k.
    let coord = (p - grid.min) / grid.voxel_size - 0.5;
    let i = floor(coord);
    let f = coord - i;
    let f2 = f * f;
    let f3 = f2 * f;
    // The B-spline's weights for voxels i - 1 to i + 2.
    let w0 = (1.0 - 3.0 * f + 3.0 * f2 - f3) / 6.0;
    let w1 = (4.0 - 6.0 * f2 + 3.0 * f3) / 6.0;
    let w2 = (1.0 + 3.0 * f + 3.0 * f2 - 3.0 * f3) / 6.0;
    let w3 = f3 / 6.0;
    let g0 = w0 + w1;
    let g1 = w2 + w3;
    // Where to sample between voxels i - 1 and i, and between i + 1 and i + 2, in texture
    // coordinates.
    let c0 = (i - 0.5 + w1 / g0) / resolution;
    let c1 = (i + 1.5 + w3 / g1) / resolution;

    var total = 0.0;
    for (var corner = 0u; corner < 8u; corner++) {
        let high = vec3<bool>((corner & 1u) != 0u, (corner & 2u) != 0u, (corner & 4u) != 0u);
        let uvw = select(c0, c1, high);
        let weight = select(g0, g1, high);
        total += weight.x * weight.y * weight.z
            * textureSampleLevel(sdf_texture, sdf_sampler, uvw, 0.0).r;
    }
    return total;
}

// Outward surface normal at `p` in the grid's space, from central differences of the
// smooth field.
fn sdf_normal(p: vec3<f32>) -> vec3<f32> {
    let e = vec2<f32>(grid.voxel_size * 0.5, 0.0);
    return normalize(vec3<f32>(
        sdf_smooth(p + e.xyy) - sdf_smooth(p - e.xyy),
        sdf_smooth(p + e.yxy) - sdf_smooth(p - e.yxy),
        sdf_smooth(p + e.yyx) - sdf_smooth(p - e.yyx),
    ));
}
