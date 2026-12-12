// The lowest value of a field on each of its grid's six faces, to tell whether a result
// reaches the grid's edge. One invocation per voxel of a face; `id.z` is the face, in the
// order -x, +x, -y, +y, -z, +z.

import package::common_types::SdfGrid;

@group(0) @binding(0)
var field: texture_3d<f32>;

@group(0) @binding(1)
var<uniform> grid: SdfGrid;

/// Each face's lowest value, as `order_key`, complemented so that the lowest value is the
/// largest and a buffer cleared to zero holds none yet.
@group(0) @binding(2)
var<storage, read_write> lowest: array<atomic<u32>, 6>;

/// `value`'s bits, reordered so that unsigned integers sort as the floats do.
fn order_key(value: f32) -> u32 {
    let bits = bitcast<u32>(value);
    if (bits & 0x80000000u) != 0u {
        return ~bits;
    }
    return bits | 0x80000000u;
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let face = id.z;
    if face >= 6u {
        return;
    }
    let axis = face / 2u;
    // The two axes across the face, in order.
    let across = vec2<u32>((axis + 1u) % 3u, (axis + 2u) % 3u);
    let n = grid.resolution;
    if id.x >= n[across.x] || id.y >= n[across.y] {
        return;
    }
    var voxel = vec3<u32>(0u);
    voxel[across.x] = id.x;
    voxel[across.y] = id.y;
    voxel[axis] = select(0u, n[axis] - 1u, face % 2u == 1u);
    let value = textureLoad(field, vec3<i32>(voxel), 0).r;
    atomicMax(&lowest[face], ~order_key(value));
}
