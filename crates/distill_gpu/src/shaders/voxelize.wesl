// Samples the signed distance to a triangle mesh into a sparse field: see `sparse.wesl`.
// Distances come from a BVH closest-point query; the sign from the generalized winding
// number, which stays right where the mesh has holes.
//
// `sample_coarse` samples the field at every cell's corners; `choose` gives a brick to
// each cell the surface may come within the band of; `sample_bricks` samples every voxel
// of the bricks, but for those a field of the mesh voxelized before holds already, which
// `copy_bricks` copies. Mirrors `distill_core::SparseField`, whose band is `BAND_VOXELS` either
// side; here the band can be deeper, as far as a pipeline's first step reads.
//
// Each pass binds only what it uses, as a stage may have at most 8 storage buffers.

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

// One per BVH node, at the node's index.
@group(0) @binding(2)
var<storage, read> dipoles: array<Dipole>;

// A piece of the mesh's boundary: a sphere holding some of its edges, and their length,
// in model units. Mirrors `distill_core::GpuBoundary`.
struct Boundary {
    center: vec3<f32>,
    radius: f32,
    length: f32,
}

// The mesh's boundary in pieces: Bvh::boundary. One of no length for a closed mesh.
@group(0) @binding(3)
var<storage, read> boundary: array<Boundary>;

@group(1) @binding(0)
var<uniform> grid: SdfGrid;

// The field at the cells' corners, in voxels, cells + 1 along each axis, x fastest.
@group(1) @binding(1)
var<storage, read_write> coarse: array<f32>;

// Whether each corner proves the field's sign cannot change over the window of any cell
// it is a corner of: 1 if so, else 0. See `one_sided`.
@group(1) @binding(2)
var<storage, read_write> sided: array<u32>;

// How far from the surface the field holds its values in bricks.
@group(1) @binding(3)
var<uniform> band: Band;

// Each cell's brick, or EMPTY.
@group(2) @binding(0)
var<storage, read_write> table: array<u32>;

// Each brick's cell.
@group(2) @binding(1)
var<storage, read_write> brick_cells: array<u32>;

// How many bricks `choose` gave out.
@group(2) @binding(2)
var<storage, read_write> brick_count: atomic<u32>;

// The slots of the bricks to sample, from the front, and of those a field held before,
// from the back.
@group(2) @binding(3)
var<storage, read_write> order: array<u32>;

// How many slots `order` holds from each end.
struct Sorted {
    fresh: atomic<u32>,
    held: atomic<u32>,
}

@group(2) @binding(4)
var<storage, read_write> sorted: Sorted;

// The part of the work a dispatch does, so that heavy work can be spread over frames: the
// layers of coarse points `sample_coarse` samples, or which of its end of `order`
// `sample_bricks` or `copy_bricks` goes over.
struct Part {
    first: u32,
    end: u32,
}

@group(3) @binding(0)
var<uniform> part: Part;

// The pool: SIDE³ texels a brick.
@if(whole_floats) @group(3) @binding(1)
var pool: texture_storage_3d<r32float, write>;
@else @group(3) @binding(1)
var pool: texture_storage_3d<r16float, write>;

// A field of the same mesh voxelized before, on a grid with the same voxels where both
// reach, whose bricks need not be sampled again.
struct Held {
    // What to add to a cell to have the same cell of the held field.
    offset: vec3<i32>,
    // Whether there is such a field: 0 or 1.
    exists: u32,
    resolution: vec3<u32>,
    pad: u32,
}

@group(3) @binding(2)
var<uniform> held: Held;

// The held field's table and pool.
@group(3) @binding(3)
var<storage, read> held_table: array<u32>;

@group(3) @binding(4)
var held_pool: texture_3d<f32>;

// Same as distill_core's sparse REACH.
const REACH: u32 = 1u;

// A bound on how much the winding number changes over any straight path of `reach` from
// `p`, in model units, every point of it at least `clear`, more than 0, from the mesh.
fn winding_change(p: vec3<f32>, reach: f32, clear: f32) -> f32 {
    var change = 0.0;
    for (var i = 0u; i < arrayLength(&boundary); i++) {
        let piece = boundary[i];
        // The boundary is part of the mesh, so it is no nearer than `clear` either.
        let away = max(distance(p, piece.center) - piece.radius - reach, clear);
        if (piece.length > 0.0) {
            change += piece.length / (away * away);
        }
    }
    return change * reach / (4.0 * PI);
}

const PI: f32 = 3.14159265358979;
// Same as distill_core::WINDING_FAR_FIELD.
const WINDING_FAR_FIELD: f32 = 2.0;

// distill_core's median split halves the triangles per level, so 2^32 triangles need at most
// 31 levels. Depth-first traversal holds at most one pending sibling per level.
const STACK_SIZE: u32 = 64u;

fn aabb_distance(node: BvhNode, p: vec3<f32>) -> f32 {
    return distance_to_aabb(p, node.aabb.min, node.aabb.max);
}

// Unsigned distance from `p` to the closest triangle. Mirrors Bvh::closest_distance.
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
            // Push the farther child first so the nearer one is visited next.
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

// Signed solid angle the triangle subtends at `p`; positive when `p` is behind it.
// Mirrors Triangle::solid_angle.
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

// Generalized winding number of the mesh at `p`, with far nodes summed through their
// dipoles. Mirrors Bvh::winding_number.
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

// The distance to the mesh at voxel `id`'s centre, in model units, and the winding
// number there.
fn sample_mesh(id: vec3<u32>) -> vec2<f32> {
    // Same as SdfGrid::voxel_center.
    let p = grid.min + (vec3<f32>(id) + 0.5) * grid.voxel_size;
    return vec2<f32>(closest_distance(p), winding_number(p));
}

// The signed distance to the mesh at voxel `id`'s centre, in model units: negative where
// |w| > 0.5, so meshes wound inward work too.
fn signed_distance(id: vec3<u32>) -> f32 {
    let sample = sample_mesh(id);
    return select(sample.x, -sample.x, abs(sample.y) > 0.5);
}

// How far the winding number must be from 0.5 at a corner, over and above the bound on how
// fast it changes, for its side of 0.5 to be trusted: what summing far nodes through their
// dipoles can have moved it by.
const WINDING_MARGIN: f32 = 0.05;

// The farthest any voxel `choose` judges a cell by lies from one of the cell's corners, in
// voxels: those voxels run from REACH before the cell to REACH past its BRICK + 1, so
// BRICK + REACH along each axis from either end, or fewer where the grid ends.
const WINDOW_REACH: f32 = f32(BRICK + REACH) * 1.7320508;

// Whether the corner at voxel `at`, `value` voxels from the mesh with winding number
// `winding`, proves the field's sign cannot change over the window of any cell it is a
// corner of: see `choose`. Sampled once a corner, rather than by each of its eight cells,
// as summing the boundary's pieces is the heaviest part of choosing.
fn one_sided(at: vec3<u32>, value: f32, winding: f32) -> bool {
    // A closed mesh has no seams: its sign changes only across it, which a cell `choose`
    // proves far from it never holds.
    var change = 0.0;
    if (has_boundary()) {
        // Every point on the way from the corner to those voxels is at least `clear` from
        // the mesh.
        let clear = (abs(value) - WINDOW_REACH) * grid.voxel_size;
        if (clear <= 0.0) {
            return false;
        }
        let p = grid.min + (vec3<f32>(at) + 0.5) * grid.voxel_size;
        change = winding_change(p, WINDOW_REACH * grid.voxel_size, clear);
    }
    return abs(abs(winding) - 0.5) > change + WINDING_MARGIN;
}

// Whether the mesh has a boundary: its buffer is never empty, and a piece of no length
// stands for none.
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
    // Rounded to a half float, as bricks are, so a corner a brick holds too is the same in
    // both, and a value passed through a step is kept exactly.
    let distance = sdf_to_texel(select(sample.x, -sample.x, abs(sample.y) > 0.5), grid);
    let index = corner_index_of(corner, cells());
    coarse[index] = distance;
    sided[index] = u32(one_sided(at, distance, sample.y));
}

// Whether `cell`, of `n`, gets a brick: unless its corners show the field cannot come within its band at any
// voxel its brick is chosen by, those of the brick and REACH past it: the field is a
// distance, so it is no nearer than a corner's value less how far a voxel is from it (see
// `corners_prove_far`). Or unless a corner shows the field's sign cannot change over those voxels either: a
// mesh's holes leave seams where the winding number crosses 0.5, which can lie far from
// any triangle. Away from the mesh it changes no faster than the boundary's length over
// 4π times the distance squared, summed over its pieces, so a corner far enough from both
// the mesh's boundary and 0.5 rules a seam out. A closed mesh has no boundary, so any far
// corner rules it out. Each corner judges that once, as it is sampled: see `one_sided`.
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
    // Corners on both sides can only be told apart by a seam the bound missed, as the
    // winding number is summed only roughly far away: a brick there too.
    return !(far && fixed_sign) || (inside != 0u && inside != 8u);
}

// Gives bricks to the cells that need one, sorted into those to copy and those to sample.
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

// The slot of the brick the held field has for `cell` with the values it would be sampled
// to here, or EMPTY. A brick past a grid's far faces holds the last voxel's value there, so
// one that is on either grid must lie as far from the face on both.
fn held_slot(cell: vec3<u32>) -> u32 {
    let there = vec3<i32>(cell) + held.offset;
    let n = cells_of(held.resolution);
    if (held.exists == 0u || any(there < vec3<i32>(0)) || any(there >= vec3<i32>(n))) {
        return EMPTY;
    }
    // Voxels from the brick's far layer to the last, or less than none past it.
    let left = vec3<i32>(grid.resolution) - 1 - vec3<i32>(cell * BRICK + BRICK);
    let left_there = vec3<i32>(held.resolution) - 1 - (there * i32(BRICK) + i32(BRICK));
    if (any(min(left, vec3<i32>(0)) != min(left_there, vec3<i32>(0)))) {
        return EMPTY;
    }
    return held_table[cell_index_of(vec3<u32>(there), n)];
}

// Copies bricks the held field has, one workgroup a brick, as `sample_bricks` goes over
// those it does not.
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

// Counts the cells that need a brick and leaves every one without, in place of `choose`: the
// field is its corners alone, as a rough look at a mesh over a large grid needs.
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

// One workgroup a brick, of a row of its texels each along z; workgroups past 65535 along
// x go on along y.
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
        // Past the grid's far faces, the last voxel's value, as sampling holds it.
        let voxel = min(cell * BRICK + texel, last);
        let value = sdf_to_texel(signed_distance(voxel), grid);
        textureStore(pool, origin + texel, vec4<f32>(value, 0.0, 0.0, 0.0));
    }
}
