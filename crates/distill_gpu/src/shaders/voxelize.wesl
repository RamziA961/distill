// Samples the signed distance to a triangle mesh at the center of every voxel of a grid and
// writes it to a 3D texture. Distances come from a BVH closest-point query; the sign from
// counting crossings along one ray (wrong where the mesh has holes).

import package::common_types::{BvhNode, SdfGrid, Triangle};
import package::distance_fns::{closest_point_on_triangle, distance_to_aabb};
import package::util_fns::{ray_aabb_intersect, ray_triangle_intersect};

@group(0) @binding(0)
var sdf: texture_storage_3d<r32float, write>;

@group(0) @binding(1)
var<storage, read> triangles: array<Triangle>;

@group(0) @binding(2)
var<storage, read> bvh_nodes: array<BvhNode>;

@group(0) @binding(3)
var<uniform> grid: SdfGrid;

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

// True if a ray from `p` crosses the mesh an odd number of times.
fn is_inside(p: vec3<f32>) -> bool {
    // Not aligned with an axis, so it rarely runs exactly along edges of axis-aligned meshes.
    let dir = vec3<f32>(1.0, 0.5, 0.3);
    var crossings = 0u;
    var stack: array<u32, STACK_SIZE>;
    var top = 1u;
    stack[0] = 0u;

    while (top > 0u) {
        top -= 1u;
        let node = bvh_nodes[stack[top]];
        if (!ray_aabb_intersect(p, dir, node.aabb).hit) {
            continue;
        }

        if (node.triangle_count > 0u) {
            for (var i = 0u; i < node.triangle_count; i++) {
                let tri = triangles[node.left_index + i];
                if (ray_triangle_intersect(p, dir, tri.a, tri.b, tri.c).hit) {
                    crossings += 1u;
                }
            }
        } else if (top + 2u <= STACK_SIZE) {
            stack[top] = node.left_index;
            stack[top + 1u] = node.right_index;
            top += 2u;
        }
    }
    return crossings % 2u == 1u;
}

@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id >= vec3<u32>(grid.resolution))) {
        return;
    }
    // Same as SdfGrid::voxel_center.
    let p = grid.min + (vec3<f32>(id) + 0.5) * grid.voxel_size;
    let distance = closest_distance(p);
    textureStore(sdf, id, vec4<f32>(select(distance, -distance, is_inside(p)), 0.0, 0.0, 0.0));
}
