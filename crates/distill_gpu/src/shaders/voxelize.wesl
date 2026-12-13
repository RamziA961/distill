// Samples the signed distance to a triangle mesh into a sparse field: see `sparse.wesl`.
// Distances come from a BVH closest-point query; the sign from the generalized winding
// number, which stays right where the mesh has holes.
//
// `sample_coarse` samples the field at every cell's corners; `choose` gives a brick to
// each cell the surface may come within the band of; `sample_bricks` samples every voxel
// of the bricks. Mirrors `distill_core::SparseField`.
//
// A field voxelized before is extended with bricks for the cells a pipeline's first step
// read without one: `extend` keeps the field's bricks in their slots and gives the cells
// read the slots after, `copy_bricks` copies the field's bricks over, and
// `sample_bricks` samples only the new ones. The coarse grid is copied.
//
// Each pass binds only what it uses, as a stage may have at most 8 storage buffers.

import package::common_types::{BvhNode, Dipole, SdfGrid, Triangle, sdf_to_texel};
import package::distance_fns::{closest_point_on_triangle, distance_to_aabb};
import package::sparse::{
    BAND_VOXELS, BRICK, EMPTY, SIDE, atlas_origin, cell_at, cell_index_of, cells_of,
    corner_index_of, corner_voxel_of,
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

// Each cell's brick, or EMPTY.
@group(2) @binding(0)
var<storage, read_write> table: array<u32>;

// Each brick's cell.
@group(2) @binding(1)
var<storage, read_write> brick_cells: array<u32>;

// How many bricks `choose` gave out.
@group(2) @binding(2)
var<storage, read_write> brick_count: atomic<u32>;

// The table of the field `extend` extends.
@group(2) @binding(3)
var<storage, read> base_table: array<u32>;

// Which cells a pipeline's first step read: see `Demand` in `sparse.wesl`, read here.
struct Marks {
    generation: u32,
    leaks: u32,
    pad0: u32,
    pad1: u32,
    marks: array<u32>,
}

@group(2) @binding(4)
var<storage, read> demand: Marks;

// The pool of the field `extend` extends, for `copy_bricks`.
@group(2) @binding(5)
var base_pool: texture_3d<f32>;

// The part of the work a dispatch does, so that heavy work can be spread over frames: the
// layers of coarse points `sample_coarse` samples, or the bricks `sample_bricks` samples.
struct Part {
    first: u32,
    end: u32,
}

@group(3) @binding(0)
var<uniform> part: Part;

// The pool: SIDE³ texels a brick.
@group(3) @binding(1)
var pool: texture_storage_3d<r16float, write>;

// Same as distill_core's sparse REACH.
const REACH: u32 = 1u;

// A bound on how much the winding number changes over any straight path of `reach` from
// `p`, in model units, every point of it at least `clear` from the mesh; or a negative
// number if none can be given, the path reaching the boundary.
fn winding_change(p: vec3<f32>, reach: f32, clear: f32) -> f32 {
    var change = 0.0;
    for (var i = 0u; i < arrayLength(&boundary); i++) {
        let piece = boundary[i];
        // The boundary is part of the mesh, so it is no nearer than `clear` either.
        let away = max(distance(p, piece.center) - piece.radius - reach, clear);
        if (piece.length > 0.0) {
            if (away <= 0.0) {
                return -1.0;
            }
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
    // Every point on the way from the corner to those voxels is at least `clear` from the
    // mesh.
    let clear = (abs(value) - WINDOW_REACH) * grid.voxel_size;
    if (clear <= 0.0) {
        return false;
    }
    let p = grid.min + (vec3<f32>(at) + 0.5) * grid.voxel_size;
    let change = winding_change(p, WINDOW_REACH * grid.voxel_size, clear);
    return change >= 0.0 && abs(abs(winding) - 0.5) > change + WINDING_MARGIN;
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

// A cell gets a brick unless a corner shows the surface cannot come within the band of
// any voxel its brick is chosen by, those of the brick and REACH past it: the field is a
// distance, so it is no nearer than a corner's value less how far those voxels are from
// it. Or unless a corner shows the field's sign cannot change over those voxels either: a
// mesh's holes leave seams where the winding number crosses 0.5, which can lie far from
// any triangle. Away from the mesh it changes no faster than the boundary's length over
// 4π times the distance squared, summed over its pieces, so a corner far enough from both
// the mesh's boundary and 0.5 rules a seam out. A closed mesh has no boundary, so any far
// corner rules it out. Each corner judges that once, as it is sampled: see `one_sided`.
@compute @workgroup_size(4, 4, 4)
fn choose(@builtin(global_invocation_id) cell: vec3<u32>) {
    let n = cells();
    if (any(cell >= n)) {
        return;
    }
    let origin = vec3<i32>(cell * BRICK);
    let last = vec3<i32>(grid.resolution) - 1;
    let low = clamp(origin - i32(REACH), vec3<i32>(0), last);
    let high = clamp(origin + i32(BRICK + REACH), vec3<i32>(0), last);
    var far = false;
    var fixed_sign = false;
    var inside = 0u;
    for (var corner = 0u; corner < 8u; corner++) {
        let step = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
        let index = corner_index_of(cell + step, n);
        let value = coarse[index];
        let at = vec3<i32>(corner_voxel_of(cell + step, grid.resolution));
        let farthest = length(vec3<f32>(max(at - low, high - at)));
        far = far || abs(value) > BAND_VOXELS + farthest;
        fixed_sign = fixed_sign || sided[index] != 0u;
        inside += u32(value < 0.0);
    }
    // Corners on both sides can only be told apart by a seam the bound missed, as the
    // winding number is summed only roughly far away: a brick there too.
    let near = !(far && fixed_sign) || (inside != 0u && inside != 8u);
    let index = cell_index_of(cell, n);
    if (near) {
        let slot = atomicAdd(&brick_count, 1u);
        table[index] = slot;
        brick_cells[slot] = index;
    } else {
        table[index] = EMPTY;
    }
}

// One workgroup a brick, of a row of its texels each along z; workgroups past 65535 along
// x go on along y.
@compute @workgroup_size(9, 9, 1)
fn sample_bricks(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    let slot = part.first + group.x + group.y * 65535u;
    if (slot >= part.end) {
        return;
    }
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

// Gives each cell the brick it had in the field extended, in the same slot, and each cell
// read without one a slot after those: `brick_count` starts at the field's count.
@compute @workgroup_size(4, 4, 4)
fn extend(@builtin(global_invocation_id) cell: vec3<u32>) {
    let n = cells();
    if (any(cell >= n)) {
        return;
    }
    let index = cell_index_of(cell, n);
    let had = base_table[index];
    if (had != EMPTY) {
        table[index] = had;
        brick_cells[had] = index;
    } else if (demand.marks[index] != 0u) {
        let slot = atomicAdd(&brick_count, 1u);
        table[index] = slot;
        brick_cells[slot] = index;
    } else {
        table[index] = EMPTY;
    }
}

// Copies the bricks in the slots `part` gives from the field extended into the pool.
@compute @workgroup_size(9, 9, 1)
fn copy_bricks(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    let slot = part.first + group.x + group.y * 65535u;
    if (slot >= part.end) {
        return;
    }
    let base = atlas_origin(slot, textureDimensions(base_pool).xy / SIDE);
    let to = atlas_origin(slot, textureDimensions(pool).xy / SIDE);
    for (var z = 0u; z < SIDE; z++) {
        let texel = vec3<u32>(local.xy, z);
        let value = textureLoad(base_pool, base + texel, 0).x;
        textureStore(pool, to + texel, vec4<f32>(value, 0.0, 0.0, 0.0));
    }
}
