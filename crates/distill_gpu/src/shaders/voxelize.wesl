// Samples the signed distance to a triangle mesh at the center of every voxel of a grid and
// writes it to a 3D texture. Distances come from a BVH closest-point query; the sign from
// the generalized winding number, which stays right where the mesh has holes.

import package::common_types::{BvhNode, Dipole, SdfGrid, Triangle, sdf_to_texel};
import package::distance_fns::{closest_point_on_triangle, distance_to_aabb};

@group(0) @binding(0)
var sdf: texture_storage_3d<r16float, write>;

@group(0) @binding(1)
var<storage, read> triangles: array<Triangle>;

@group(0) @binding(2)
var<storage, read> bvh_nodes: array<BvhNode>;

@group(0) @binding(3)
var<uniform> grid: SdfGrid;

// One per BVH node, at the node's index.
@group(0) @binding(4)
var<storage, read> dipoles: array<Dipole>;

// The part of the grid this dispatch fills: rows along y of layers along z. A whole grid
// can take the GPU longer than a driver lets one job run, so it is filled a slab at a time.
struct Slab {
    first_row: u32,
    end_row: u32,
    first_layer: u32,
    end_layer: u32,
}

@group(1) @binding(0)
var<uniform> slab: Slab;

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

@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let id = invocation + vec3<u32>(0u, slab.first_row, slab.first_layer);
    if (any(id >= grid.resolution) || id.y >= slab.end_row || id.z >= slab.end_layer) {
        return;
    }
    // Same as SdfGrid::voxel_center.
    let p = grid.min + (vec3<f32>(id) + 0.5) * grid.voxel_size;
    let distance = closest_distance(p);
    // Inside where |w| > 0.5, so meshes wound inward work too.
    let inside = abs(winding_number(p)) > 0.5;
    let value = sdf_to_texel(select(distance, -distance, inside), grid);
    textureStore(sdf, id, vec4<f32>(value, 0.0, 0.0, 0.0));
}
