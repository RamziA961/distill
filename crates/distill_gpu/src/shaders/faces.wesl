// Checks whether a field fits its grid, which shows how much room a result needs.
// `distill_gpu::FaceCheck` runs this.
//
// It finds:
//
// - the lowest value on each of the grid's six faces, which is negative if the solid is cut off
//   there
// - the lowest value that the field would have one voxel past each face
// - the box of the voxels inside the solid
//
// The box only depends on the sign of each value. The size of the values is less reliable: a field
// can be steeper or shallower than a distance, and far from its surface it can depend on the grid
// itself. Which voxels are inside, on the other hand, is exactly what the result is.

import package::sparse::field_at;
import package::sparse_field::grid;

/// What both passes find. The buffer is first cleared to zero, which means that nothing has been
/// found yet.
struct Found {
    /// The lowest value on each face, in the order -x, +x, -y, +y, -z, +z. The values are stored
    /// as `order_key`s with all bits inverted, so that the lowest value has the largest number.
    lowest: array<atomic<u32>, 6>,
    /// The lowest value one voxel past each face, stored in the same way as `lowest`. It is
    /// estimated by continuing in a straight line from the voxel inside the face through the one
    /// on it.
    past: array<atomic<u32>, 6>,
    /// The lowest index of any voxel inside the solid, along each axis. The bits are inverted,
    /// so that the lowest index has the largest number.
    solid_min: array<atomic<u32>, 3>,
    /// The highest index of any voxel inside the solid along each axis, plus one.
    solid_max: array<atomic<u32>, 3>,
}

@group(1) @binding(0)
var<storage, read_write> found: Found;

/// The bits of `value`, rearranged so that they sort as unsigned integers in the same order as
/// the floats. `extent.wesl` uses this too.
fn order_key(value: f32) -> u32 {
    let bits = bitcast<u32>(value);
    if (bits & 0x80000000u) != 0u {
        return ~bits;
    }
    return bits | 0x80000000u;
}

// There is one invocation for each voxel of a face. `id.z` is the number of the face.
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
    let value = field_at(voxel) * grid.voxel_size;
    atomicMax(&found.lowest[face], ~order_key(value));
    if n[axis] < 2u {
        return;
    }
    var inner = voxel;
    inner[axis] = select(1u, n[axis] - 2u, face % 2u == 1u);
    let inside = field_at(inner) * grid.voxel_size;
    atomicMax(&found.past[face], ~order_key(2.0 * value - inside));
}

// The box of the voxels inside the solid that this workgroup finds, stored in the same way as in
// `Found`. With this, each workgroup writes to the buffer once, instead of once for each voxel.
var<workgroup> group_min: array<atomic<u32>, 3>;
var<workgroup> group_max: array<atomic<u32>, 3>;

// There is one invocation for each voxel of the grid.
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
    if all(id < grid.resolution) && field_at(id) < 0.0 {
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
