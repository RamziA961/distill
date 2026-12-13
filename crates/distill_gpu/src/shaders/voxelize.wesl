// Samples the signed distance to a triangle mesh into a sparse field, then writes it out
// as a dense 3D texture. Distances come from a BVH closest-point query; the sign from the
// generalized winding number, which stays right where the mesh has holes.
//
// The grid is cut into cells of BRICK³ voxels. `sample_coarse` samples the field at every
// cell's corners;
// `choose` gives a brick to each cell the surface may come within the band of; `fine`
// samples every voxel of the bricks; `densify` fills the dense texture from the bricks,
// and elsewhere from the coarse grid. Mirrors `distill_core::SparseField`.

import package::common_types::{BvhNode, Dipole, SdfGrid, Triangle, sdf_to_texel};
import package::distance_fns::{closest_point_on_triangle, distance_to_aabb};

@group(0) @binding(0)
var<storage, read> triangles: array<Triangle>;

@group(0) @binding(1)
var<storage, read> bvh_nodes: array<BvhNode>;

// One per BVH node, at the node's index.
@group(0) @binding(2)
var<storage, read> dipoles: array<Dipole>;

@group(1) @binding(0)
var<uniform> grid: SdfGrid;

// The field at the cells' corners, in voxels, cells + 1 along each axis, x fastest: each
// the voxel at the corner, or the last voxel where a cell at the grid's far faces is
// partial.
@group(1) @binding(1)
var<storage, read_write> coarse: array<Corner>;

// A cell corner's sample: its signed distance, in voxels, and whether it proves the field's
// sign cannot change over the window of any cell it is a corner of (1 if so, else 0), which
// `choose` reads.
struct Corner {
    distance: f32,
    one_sided: u32,
}

// Each cell's brick, or EMPTY.
@group(1) @binding(2)
var<storage, read_write> table: array<u32>;

// Each brick's cell.
@group(1) @binding(3)
var<storage, read_write> brick_cells: array<u32>;

// How many bricks `choose` gave out.
@group(1) @binding(4)
var<storage, read_write> brick_count: atomic<u32>;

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

// The part of the work a dispatch does, so that heavy work can be spread over frames: the
// layers of coarse points `sample_coarse` samples, the bricks `sample_bricks` samples, or
// the layers of voxels `densify` writes; and where bricks are in the pool, as bricks along
// x and y of its atlas.
struct Part {
    first: u32,
    end: u32,
    atlas: vec2<u32>,
}

@group(2) @binding(0)
var<uniform> part: Part;

// The pool: SIDE³ texels a brick, written by `fine`.
@group(2) @binding(1)
var pool_out: texture_storage_3d<r16float, write>;

// The pool, read by `densify`, and the dense texture it fills.
@group(2) @binding(2)
var pool_in: texture_3d<f32>;

@group(2) @binding(3)
var sdf: texture_storage_3d<r16float, write>;

// Same as distill_core::BRICK.
const BRICK: u32 = 8u;
// Values a brick holds along each side: its own and the next cell's first layer.
const SIDE: u32 = 9u;
// Same as distill_core's sparse BAND_VOXELS and REACH.
const BAND_VOXELS: f32 = 3.0;
const REACH: u32 = 1u;
const EMPTY: u32 = 0xffffffffu;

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
    return (grid.resolution + BRICK - 1u) / BRICK;
}

fn cell_index(cell: vec3<u32>) -> u32 {
    let n = cells();
    return cell.x + cell.y * n.x + cell.z * n.x * n.y;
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

// The voxel at the corner of cells `corner` away from the grid's first.
fn corner_voxel(corner: vec3<u32>) -> vec3<u32> {
    return min(corner * BRICK, grid.resolution - 1u);
}

fn corner_index(corner: vec3<u32>) -> u32 {
    let n = cells() + 1u;
    return corner.x + corner.y * n.x + corner.z * n.x * n.y;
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
    let at = corner_voxel(corner);
    let sample = sample_mesh(at);
    let distance = select(sample.x, -sample.x, abs(sample.y) > 0.5) / grid.voxel_size;
    let sided = u32(one_sided(at, distance, sample.y));
    coarse[corner_index(corner)] = Corner(distance, sided);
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
    var one_sided = false;
    var inside = 0u;
    for (var corner = 0u; corner < 8u; corner++) {
        let step = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
        let sample = coarse[corner_index(cell + step)];
        let value = sample.distance;
        let at = vec3<i32>(corner_voxel(cell + step));
        let farthest = length(vec3<f32>(max(at - low, high - at)));
        far = far || abs(value) > BAND_VOXELS + farthest;
        one_sided = one_sided || sample.one_sided != 0u;
        inside += u32(value < 0.0);
    }
    // Corners on both sides can only be told apart by a seam the bound missed, as the
    // winding number is summed only roughly far away: a brick there too.
    let near = !(far && one_sided) || (inside != 0u && inside != 8u);
    if (near) {
        let slot = atomicAdd(&brick_count, 1u);
        table[cell_index(cell)] = slot;
        brick_cells[slot] = cell_index(cell);
    } else {
        table[cell_index(cell)] = EMPTY;
    }
}

// Where brick `slot` starts in the pool.
fn atlas_origin(slot: u32) -> vec3<u32> {
    let a = part.atlas;
    return vec3<u32>(slot % a.x, (slot / a.x) % a.y, slot / (a.x * a.y)) * SIDE;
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
    let n = cells();
    let index = brick_cells[slot];
    let cell = vec3<u32>(index % n.x, (index / n.x) % n.y, index / (n.x * n.y));
    let last = grid.resolution - 1u;
    for (var z = 0u; z < SIDE; z++) {
        let texel = vec3<u32>(local.xy, z);
        // Past the grid's far faces, the last voxel's value, as sampling holds it.
        let voxel = min(cell * BRICK + texel, last);
        let value = sdf_to_texel(signed_distance(voxel), grid);
        textureStore(pool_out, atlas_origin(slot) + texel, vec4<f32>(value, 0.0, 0.0, 0.0));
    }
}

// The value at `local` in `cell`'s brick, in voxels, if it has one: `found` says whether.
var<private> found: bool;

fn in_brick(cell: vec3<u32>, local: vec3<u32>) -> f32 {
    let slot = table[cell_index(cell)];
    found = slot != EMPTY;
    if (!found) {
        return 0.0;
    }
    return textureLoad(pool_in, atlas_origin(slot) + local, 0).x;
}

// The corners of `cell`, which has no brick, interpolated at voxel `id`. Mirrors
// SparseField::far.
fn far(id: vec3<u32>, cell: vec3<u32>) -> f32 {
    let low = corner_voxel(cell);
    let high = corner_voxel(cell + 1u);
    let span = vec3<f32>(max(high - low, vec3<u32>(1u)));
    let t = clamp(vec3<f32>(id - low) / span, vec3<f32>(0.0), vec3<f32>(1.0));
    var value = 0.0;
    for (var corner = 0u; corner < 8u; corner++) {
        let step = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
        let weight = select(1.0 - t, t, step == vec3<u32>(1u));
        value += weight.x * weight.y * weight.z * coarse[corner_index(cell + step)].distance;
    }
    // Each face of the cell a neighbour's brick holds bounds the field here: it changes no
    // faster than a distance, so it is within the distance to the face of the value there,
    // straight across. Mirrors SparseField::far.
    let n = cells();
    let last = grid.resolution - 1u;
    var least = -3.4e38;
    var most = 3.4e38;
    for (var axis = 0u; axis < 3u; axis++) {
        for (var side = 0u; side < 2u; side++) {
            var next = cell;
            if (side == 1u) {
                next[axis] += 1u;
                if (next[axis] >= n[axis]) {
                    continue;
                }
            } else {
                if (cell[axis] == 0u) {
                    continue;
                }
                next[axis] -= 1u;
            }
            let slot = table[cell_index(next)];
            if (slot == EMPTY) {
                continue;
            }
            var face = id;
            face[axis] = (cell[axis] + side) * BRICK;
            if (face[axis] > last[axis]) {
                continue;
            }
            let held = textureLoad(pool_in, atlas_origin(slot) + face - next * BRICK, 0).x;
            let across = f32(max(face[axis], id[axis]) - min(face[axis], id[axis]));
            least = max(least, held - across);
            most = min(most, held + across);
        }
    }
    return clamp(value, min(least, most), most);
}

// The field at voxel `id`, in voxels: from a brick holding it, the cell's own or, on a
// cell's low faces, a brick of a cell before, which holds it too; otherwise the coarse
// grid. Mirrors SparseField::at.
@compute @workgroup_size(4, 4, 4)
fn densify(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let id = invocation + vec3<u32>(0u, 0u, part.first);
    if (any(id >= grid.resolution) || id.z >= part.end) {
        return;
    }
    let cell = id / BRICK;
    let local = id % BRICK;
    let back = (local == vec3<u32>(0u)) & (cell > vec3<u32>(0u));
    var value = 0.0;
    var held = false;
    for (var corner = 0u; corner < 8u && !held; corner++) {
        let step = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
        if (any((step == vec3<u32>(1u)) & !back)) {
            continue;
        }
        value = in_brick(cell - step, local + step * BRICK);
        held = found;
    }
    if (!held) {
        // Rounded as every value written is.
        value = sdf_to_texel(far(id, cell) * grid.voxel_size, grid);
    }
    textureStore(sdf, id, vec4<f32>(value, 0.0, 0.0, 0.0));
}
