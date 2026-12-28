// Turns a mesh into a field, by finding the distance from each voxel to the mesh.
// `distill_gpu::Voxelizer` runs this, and `sparse.wesl` explains how the field is stored.
//
// A distance has two parts:
//
// - **How far** the nearest point of the mesh is. The triangles are sorted into a tree of boxes (a
//   BVH), so that most of them can be skipped.
// - **Whether the voxel is inside**, which makes the distance negative. This comes from the winding
//   number, which says how far the mesh surrounds a point. It is still right where the mesh has
//   holes.
//
// The passes, in order:
//
// 1. `sample_coarse` finds the distance at every corner of the cells.
// 2. `choose` gives a brick to each cell where the surface may come within the band.
// 3. `sample_bricks` finds the distance at every voxel of the bricks. If an earlier field of the
//    same mesh already holds a brick, `copy_bricks` copies it instead.
//
// `distill_core::SparseField` does the same on the CPU, with a band of `BAND_VOXELS` on both sides.
// The band here can be wider, as far as a pipeline's first step reads.
//
// Each pass binds only what it uses, because a stage can have at most 8 storage buffers.

import package::common_types::{BvhNode, Dipole, SdfGrid, Triangle, sdf_to_texel};
import package::distance_fns::{closest_point_on_triangle, distance_to_aabb};
import package::sparse::{
    BRICK, Band, EMPTY, SIDE, atlas_origin, cell_at, cell_index_of, cells_of,
    corner_index_of, corner_voxel_of, corners_prove_far,
};

@group(0) @binding(0)
var<storage, read> triangles: array<Triangle>;

@group(0) @binding(1)
var<storage, read> bvh_nodes: array<BvhNode>;

// One dipole for each BVH node, at the node's index.
@group(0) @binding(2)
var<storage, read> dipoles: array<Dipole>;

// A piece of the mesh's boundary: a sphere that contains some of its edges, and the length of
// those edges, in model units. Mirrors `distill_core::GpuBoundary`.
struct Boundary {
    center: vec3<f32>,
    radius: f32,
    length: f32,
}

// The pieces of the mesh's boundary, from Bvh::boundary. A closed mesh has a single piece of
// length zero.
@group(0) @binding(3)
var<storage, read> boundary: array<Boundary>;

@group(1) @binding(0)
var<uniform> grid: SdfGrid;

// The field at the corners of the cells, in voxels. There are cells + 1 corners along each axis,
// with x changing fastest.
@group(1) @binding(1)
var<storage, read_write> coarse: array<f32>;

// For each corner, 1 if it proves that the field's sign cannot change over the window of any
// cell that it belongs to, or else 0. See `one_sided`.
@group(1) @binding(2)
var<storage, read_write> sided: array<u32>;

// How far from the surface the field holds its values in bricks.
@group(1) @binding(3)
var<uniform> band: Band;

// The brick of each cell, or EMPTY.
@group(2) @binding(0)
var<storage, read_write> table: array<u32>;

// The cell of each brick.
@group(2) @binding(1)
var<storage, read_write> brick_cells: array<u32>;

// The number of bricks that `choose` gave out.
@group(2) @binding(2)
var<storage, read_write> brick_count: atomic<u32>;

// The slots of the bricks, in two groups. Those to sample are stored from the front, and those
// that an earlier field already holds are stored from the back.
@group(2) @binding(3)
var<storage, read_write> order: array<u32>;

// How many slots `order` has from each end.
struct Sorted {
    fresh: atomic<u32>,
    held: atomic<u32>,
}

@group(2) @binding(4)
var<storage, read_write> sorted: Sorted;

// The part of the work that a dispatch does, so that heavy work can be spread over frames. For
// `sample_coarse`, it is a range of layers of the coarse grid. For `sample_bricks` and
// `copy_bricks`, it is a range of their end of `order`.
struct Part {
    first: u32,
    end: u32,
}

@group(3) @binding(0)
var<uniform> part: Part;

// The pool, in which each brick takes SIDE³ texels.
@if(whole_floats) @group(3) @binding(1)
var pool: texture_storage_3d<r32float, write>;
@else @group(3) @binding(1)
var pool: texture_storage_3d<r16float, write>;

// An earlier field of the same mesh, whose bricks do not have to be sampled again. The voxels of
// its grid lie in the same places as here, wherever both grids reach.
struct Held {
    // Added to a cell here, this gives the same cell in the earlier field.
    offset: vec3<i32>,
    // Whether there is an earlier field: 0 or 1.
    exists: u32,
    resolution: vec3<u32>,
    pad: u32,
}

@group(3) @binding(2)
var<uniform> held: Held;

// The table and the pool of the earlier field.
@group(3) @binding(3)
var<storage, read> held_table: array<u32>;

@group(3) @binding(4)
var held_pool: texture_3d<f32>;

// Must match REACH in distill_core's sparse module.
const REACH: u32 = 1u;

// The most that the winding number can change along any straight path of length `reach` from
// `p`, in model units. Every point on the path must be at least `clear` from the mesh, and
// `clear` must be more than 0.
fn winding_change(p: vec3<f32>, reach: f32, clear: f32) -> f32 {
    var change = 0.0;
    for (var i = 0u; i < arrayLength(&boundary); i++) {
        let piece = boundary[i];
        // The boundary is part of the mesh, so it is also at least `clear` away.
        let away = max(distance(p, piece.center) - piece.radius - reach, clear);
        if (piece.length > 0.0) {
            change += piece.length / (away * away);
        }
    }
    return change * reach / (4.0 * PI);
}

const PI: f32 = 3.14159265358979;
// Must match distill_core::WINDING_FAR_FIELD.
const WINDING_FAR_FIELD: f32 = 2.0;

// distill_core splits each node at the median, which halves the triangles at every level, so
// 2^32 triangles need at most 31 levels. A depth-first traversal has at most one node waiting at
// each level.
const STACK_SIZE: u32 = 64u;

fn aabb_distance(node: BvhNode, p: vec3<f32>) -> f32 {
    return distance_to_aabb(p, node.aabb.min, node.aabb.max);
}

// The unsigned distance from `p` to the closest triangle. Mirrors Bvh::closest_distance.
fn closest_distance(p: vec3<f32>) -> f32 {
    var best = 3.4e38;
    var stack: array<u32, STACK_SIZE>;
    var top = 1u;
    stack[0] = 0u;

    while (top > 0u) {
        top -= 1u;
        let node = bvh_nodes[stack[top]];
        if (aabb_distance(node, p) > best) {
            continue;
        }

        if (node.triangle_count > 0u) {
            for (var i = 0u; i < node.triangle_count; i++) {
                let tri = triangles[node.left_index + i];
                best = min(best, length(closest_point_on_triangle(p, tri.a, tri.b, tri.c) - p));
            }
        } else if (top + 2u <= STACK_SIZE) {
            // Push the farther child first, so that the nearer one is visited next.
            let left = node.left_index;
            let right = node.right_index;
            let near_left = aabb_distance(bvh_nodes[left], p) < aabb_distance(bvh_nodes[right], p);
            stack[top] = select(left, right, near_left);
            stack[top + 1u] = select(right, left, near_left);
            top += 2u;
        }
    }
    return best;
}

// The signed solid angle that the triangle subtends at `p`. It is positive when `p` is behind
// the triangle. Mirrors Triangle::solid_angle.
fn solid_angle(p: vec3<f32>, tri: Triangle) -> f32 {
    let a = tri.a - p;
    let b = tri.b - p;
    let c = tri.c - p;
    let la = length(a);
    let lb = length(b);
    let lc = length(c);
    let det = dot(a, cross(b, c));
    let den = la * lb * lc + dot(a, b) * lc + dot(b, c) * la + dot(c, a) * lb;
    return 2.0 * atan2(det, den);
}

// The generalized winding number of the mesh at `p`. Nodes that are far away are summed through
// their dipoles. Mirrors Bvh::winding_number.
fn winding_number(p: vec3<f32>) -> f32 {
    var total = 0.0;
    var stack: array<u32, STACK_SIZE>;
    var top = 1u;
    stack[0] = 0u;

    while (top > 0u) {
        top -= 1u;
        let index = stack[top];
        let node = bvh_nodes[index];
        let dipole = dipoles[index];
        let to_center = dipole.center - p;
        let distance = length(to_center);
        if (distance > WINDING_FAR_FIELD * dipole.radius) {
            total += dot(to_center, dipole.area_normal) / (distance * distance * distance);
        } else if (node.triangle_count > 0u) {
            for (var i = 0u; i < node.triangle_count; i++) {
                total += solid_angle(p, triangles[node.left_index + i]);
            }
        } else if (top + 2u <= STACK_SIZE) {
            stack[top] = node.left_index;
            stack[top + 1u] = node.right_index;
            top += 2u;
        }
    }
    return total / (4.0 * PI);
}

fn cells() -> vec3<u32> {
    return cells_of(grid.resolution);
}

// The distance to the mesh at the centre of voxel `id`, in model units, and the winding number
// there.
fn sample_mesh(id: vec3<u32>) -> vec2<f32> {
    // This is the same as SdfGrid::voxel_center.
    let p = grid.min + (vec3<f32>(id) + 0.5) * grid.voxel_size;
    return vec2<f32>(closest_distance(p), winding_number(p));
}

// The signed distance to the mesh at the centre of voxel `id`, in model units. It is negative
// where the winding number is above 0.5 or below -0.5, so meshes that are wound inward work too.
fn signed_distance(id: vec3<u32>) -> f32 {
    let sample = sample_mesh(id);
    return select(sample.x, -sample.x, abs(sample.y) > 0.5);
}

// An extra margin for the winding number. For a corner to prove which side of 0.5 it is on, it
// must differ from 0.5 by the most that it can change, plus this margin. The margin covers the
// error from summing far nodes through their dipoles.
const WINDING_MARGIN: f32 = 0.05;

// The largest distance, in voxels, from one of a cell's corners to any voxel that `choose` uses
// to judge that cell. Those voxels run from REACH before the cell to REACH past its BRICK + 1.
// That is BRICK + REACH along each axis from either end, or less where the grid ends.
const WINDOW_REACH: f32 = f32(BRICK + REACH) * 1.7320508;

// Whether the corner at voxel `at` proves that the field's sign cannot change over the window of
// any cell that it belongs to: see `choose`. The corner is `value` voxels from the mesh and has
// the winding number `winding`. Summing the pieces of the boundary is the heaviest part of
// choosing, so this is done once for each corner, and not again for each of the eight cells
// around it.
fn one_sided(at: vec3<u32>, value: f32, winding: f32) -> bool {
    // A closed mesh has no seams. Its sign only changes at the mesh itself, which is never in a
    // cell that `choose` proves to be far away.
    var change = 0.0;
    if (has_boundary()) {
        // Every point on the way from the corner to those voxels is at least this far from the
        // mesh.
        let clear = (abs(value) - WINDOW_REACH) * grid.voxel_size;
        if (clear <= 0.0) {
            return false;
        }
        let p = grid.min + (vec3<f32>(at) + 0.5) * grid.voxel_size;
        change = winding_change(p, WINDOW_REACH * grid.voxel_size, clear);
    }
    return abs(abs(winding) - 0.5) > change + WINDING_MARGIN;
}

// Whether the mesh has a boundary. The buffer is never empty, so a piece of length zero stands
// for having none.
fn has_boundary() -> bool {
    return arrayLength(&boundary) > 1u || boundary[0].length > 0.0;
}

@compute @workgroup_size(4, 4, 4)
fn sample_coarse(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let corner = invocation + vec3<u32>(0u, 0u, part.first);
    if (any(corner > cells()) || corner.z >= part.end) {
        return;
    }
    let at = corner_voxel_of(corner, grid.resolution);
    let sample = sample_mesh(at);
    // Round to a half float, as in the bricks. A corner that a brick also holds then has the
    // same value in both, and a value that a step passes through stays exactly the same.
    let distance = sdf_to_texel(select(sample.x, -sample.x, abs(sample.y) > 0.5), grid);
    let index = corner_index_of(corner, cells());
    coarse[index] = distance;
    sided[index] = u32(one_sided(at, distance, sample.y));
}

// Whether `cell`, one of `n`, gets a brick. It gets none only if its corners prove two things
// about every voxel that decides this, which are those of the brick and REACH voxels past it:
//
// - The surface is far away: the field does not come within its band there. The field is a
//   distance, so at any voxel it is at least a corner's value minus the distance to that corner
//   (see `corners_prove_far`).
// - The sign does not change there. If a mesh has holes, there are seams where the winding
//   number crosses 0.5, and these can be far from any triangle. Away from the mesh, the winding
//   number changes no faster than the boundary's length divided by 4π times the squared
//   distance, summed over the boundary's pieces. So a seam is ruled out by a corner that is far
//   enough from the boundary, with a winding number far enough from 0.5. A closed mesh has no
//   boundary, so any corner that is far away rules out a seam. This is worked out once for each
//   corner, when it is sampled: see `one_sided`.
fn needs_brick(cell: vec3<u32>, n: vec3<u32>) -> bool {
    let origin = vec3<i32>(cell * BRICK);
    let last = vec3<i32>(grid.resolution) - 1;
    let low = clamp(origin - i32(REACH), vec3<i32>(0), last);
    let high = clamp(origin + i32(BRICK + REACH), vec3<i32>(0), last);
    var values: array<f32, 8>;
    var at: array<vec3<i32>, 8>;
    var fixed_sign = false;
    var inside = 0u;
    for (var corner = 0u; corner < 8u; corner++) {
        let step = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
        let index = corner_index_of(cell + step, n);
        values[corner] = coarse[index];
        at[corner] = vec3<i32>(corner_voxel_of(cell + step, grid.resolution));
        fixed_sign = fixed_sign || sided[index] != 0u;
        inside += u32(values[corner] < 0.0);
    }
    let far = corners_prove_far(values, at, low, high, band);
    // Corners on different sides, without a surface between them, mean a seam that the bound
    // missed, because the winding number is only summed roughly far away. Give the cell a brick
    // then too.
    return !(far && fixed_sign) || (inside != 0u && inside != 8u);
}

// Gives bricks to the cells that need one, and separates those to copy from those to sample.
@compute @workgroup_size(4, 4, 4)
fn choose(@builtin(global_invocation_id) cell: vec3<u32>) {
    let n = cells();
    if (any(cell >= n)) {
        return;
    }
    let index = cell_index_of(cell, n);
    if (needs_brick(cell, n)) {
        let slot = atomicAdd(&brick_count, 1u);
        table[index] = slot;
        brick_cells[slot] = index;
        if (held_slot(cell) == EMPTY) {
            order[atomicAdd(&sorted.fresh, 1u)] = slot;
        } else {
            order[arrayLength(&order) - 1u - atomicAdd(&sorted.held, 1u)] = slot;
        }
    } else {
        table[index] = EMPTY;
    }
}

// The slot of the earlier field's brick for `cell`, if it holds the same values that sampling
// would give here, or else EMPTY. Past a grid's far faces, a brick repeats the value of the last
// voxel. A brick that reaches past the face of either grid can therefore only be used if it is
// equally far from the face in both.
fn held_slot(cell: vec3<u32>) -> u32 {
    let there = vec3<i32>(cell) + held.offset;
    let n = cells_of(held.resolution);
    if (held.exists == 0u || any(there < vec3<i32>(0)) || any(there >= vec3<i32>(n))) {
        return EMPTY;
    }
    // The number of voxels from the brick's far layer to the last voxel. It is negative if the
    // layer is past the last voxel.
    let left = vec3<i32>(grid.resolution) - 1 - vec3<i32>(cell * BRICK + BRICK);
    let left_there = vec3<i32>(held.resolution) - 1 - (there * i32(BRICK) + i32(BRICK));
    if (any(min(left, vec3<i32>(0)) != min(left_there, vec3<i32>(0)))) {
        return EMPTY;
    }
    return held_table[cell_index_of(vec3<u32>(there), n)];
}

// Copies the bricks that the earlier field holds, with one workgroup for each brick.
// `sample_bricks` handles the others.
@compute @workgroup_size(9, 9, 1)
fn copy_bricks(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    let index = part.first + group.x + group.y * 65535u;
    if (index >= part.end) {
        return;
    }
    let slot = order[arrayLength(&order) - 1u - index];
    let origin = atlas_origin(slot, textureDimensions(pool).xy / SIDE);
    let from_slot = held_slot(cell_at(brick_cells[slot], cells()));
    let from_origin = atlas_origin(from_slot, textureDimensions(held_pool).xy / SIDE);
    for (var z = 0u; z < SIDE; z++) {
        let texel = vec3<u32>(local.xy, z);
        textureStore(pool, origin + texel, textureLoad(held_pool, from_origin + texel, 0));
    }
}

// Counts the cells that need a brick, but gives them none. This is used instead of `choose` for
// a rough look at a mesh over a large grid, which only needs the corners of the cells.
@compute @workgroup_size(4, 4, 4)
fn count_bricks(@builtin(global_invocation_id) cell: vec3<u32>) {
    let n = cells();
    if (any(cell >= n)) {
        return;
    }
    table[cell_index_of(cell, n)] = EMPTY;
    if (needs_brick(cell, n)) {
        atomicAdd(&brick_count, 1u);
    }
}

// There is one workgroup for each brick. Each of its invocations fills a row of texels along z.
// After 65535 workgroups along x, they continue along y.
@compute @workgroup_size(9, 9, 1)
fn sample_bricks(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    let index = part.first + group.x + group.y * 65535u;
    if (index >= part.end) {
        return;
    }
    let slot = order[index];
    let cell = cell_at(brick_cells[slot], cells());
    let last = grid.resolution - 1u;
    let origin = atlas_origin(slot, textureDimensions(pool).xy / SIDE);
    for (var z = 0u; z < SIDE; z++) {
        let texel = vec3<u32>(local.xy, z);
        // Past the grid's far faces, use the last voxel's value, as sampling does.
        let voxel = min(cell * BRICK + texel, last);
        let value = sdf_to_texel(signed_distance(voxel), grid);
        textureStore(pool, origin + texel, vec4<f32>(value, 0.0, 0.0, 0.0));
    }
}
