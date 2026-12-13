// Where a field reaches its grid's edge: the lowest value on each of the grid's six faces,
// the lowest it heads for a voxel past each, and the box of voxels inside the solid, to
// tell how much room a result needs.
//
// Only the sign of a value is read for the box, not its size: a field can be steeper or
// shallower than a distance, and far from its surface can depend on the grid itself, but
// which voxels are inside is what the result is.

import package::common_types::{SdfGrid, sdf_from_texel};

@group(0) @binding(0)
var field: texture_3d<f32>;

@group(0) @binding(1)
var<uniform> grid: SdfGrid;

/// What both passes find, in a buffer cleared to zero, which stands for nothing found yet.
struct Found {
    /// Each face's lowest value, in the order -x, +x, -y, +y, -z, +z, as `order_key`,
    /// complemented so that the lowest value is the largest.
    lowest: array<atomic<u32>, 6>,
    /// Each face's lowest value one voxel past it, carried on from the face and the voxel
    /// inside it, kept as `lowest` is.
    past: array<atomic<u32>, 6>,
    /// The lowest index of a voxel inside along each axis, complemented so that the lowest
    /// is the largest.
    solid_min: array<atomic<u32>, 3>,
    /// The highest index of a voxel inside along each axis, plus one.
    solid_max: array<atomic<u32>, 3>,
}

@group(0) @binding(2)
var<storage, read_write> found: Found;

/// `value`'s bits, reordered so that unsigned integers sort as the floats do.
fn order_key(value: f32) -> u32 {
    let bits = bitcast<u32>(value);
    if (bits & 0x80000000u) != 0u {
        return ~bits;
    }
    return bits | 0x80000000u;
}

// One invocation per voxel of a face; `id.z` is the face.
@compute @workgroup_size(8, 8, 1)
fn faces(@builtin(global_invocation_id) id: vec3<u32>) {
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
    let value = sdf_from_texel(textureLoad(field, vec3<i32>(voxel), 0).r, grid);
    atomicMax(&found.lowest[face], ~order_key(value));
    if n[axis] < 2u {
        return;
    }
    var inner = voxel;
    inner[axis] = select(1u, n[axis] - 2u, face % 2u == 1u);
    let inside = sdf_from_texel(textureLoad(field, vec3<i32>(inner), 0).r, grid);
    atomicMax(&found.past[face], ~order_key(2.0 * value - inside));
}

// The box of the workgroup's voxels inside, kept as `Found` keeps it, so that each
// workgroup touches the buffer once rather than each voxel.
var<workgroup> group_min: array<atomic<u32>, 3>;
var<workgroup> group_max: array<atomic<u32>, 3>;

// One invocation per voxel of the grid.
@compute @workgroup_size(4, 4, 4)
fn solid(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
) {
    if local < 3u {
        atomicStore(&group_min[local], 0u);
        atomicStore(&group_max[local], 0u);
    }
    workgroupBarrier();
    // A texel has its value's sign.
    if all(id < grid.resolution) && textureLoad(field, vec3<i32>(id), 0).r < 0.0 {
        for (var axis = 0u; axis < 3u; axis++) {
            atomicMax(&group_min[axis], ~id[axis]);
            atomicMax(&group_max[axis], id[axis] + 1u);
        }
    }
    workgroupBarrier();
    if local < 3u {
        let max = atomicLoad(&group_max[local]);
        if max != 0u {
            atomicMax(&found.solid_min[local], atomicLoad(&group_min[local]));
            atomicMax(&found.solid_max[local], max);
        }
    }
}
