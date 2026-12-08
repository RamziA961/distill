// Draws the SDF stored in a 3D texture by sphere tracing it inside a proxy cuboid that
// covers the grid. Runs on the cuboid's back faces (front faces are culled), so it works
// with the camera both outside and inside the cuboid, and writes the depth of the surface
// it finds rather than of the cuboid.

import distill::common_types::{Box3, SdfGrid};
import distill::util_fns::ray_aabb_intersect;

import bevy_pbr::{
    render::forward_io::VertexOutput,
    render::mesh_view_bindings::view,
    render::pbr_fragment::pbr_input_from_standard_material,
    render::pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var sdf_texture: texture_3d<f32>;

@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var sdf_sampler: sampler;

@group(constants::MATERIAL_BIND_GROUP) @binding(102)
var<uniform> grid: SdfGrid;

// Maps world space to the grid's space and back. Updated when the entity moves.
@group(constants::MATERIAL_BIND_GROUP) @binding(103)
var<uniform> local_from_world: mat4x4<f32>;

@group(constants::MATERIAL_BIND_GROUP) @binding(104)
var<uniform> world_from_local: mat4x4<f32>;

// A ray hits the surface when the field is below this many voxels.
const HIT_VOXELS: f32 = 0.5;
// The smallest step, in voxels, so the march cannot stall near the surface.
const MIN_STEP_VOXELS: f32 = 0.5;
// Bisection steps once the march has stepped past the surface.
const REFINE_STEPS: u32 = 6u;
// Upper bound on steps; at the smallest step this crosses a 256-voxel diagonal.
const MAX_STEPS: u32 = 1024u;

struct Output {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

fn grid_side() -> f32 {
    return grid.voxel_size * f32(grid.resolution);
}

// The field at `p`, in the grid's space. Outside the grid the sampler clamps to the edge.
fn sdf(p: vec3<f32>) -> f32 {
    let uvw = (p - grid.min) / grid_side();
    return textureSampleLevel(sdf_texture, sdf_sampler, uvw, 0.0).r;
}

// Distance along the ray to the surface, or a negative value if it misses. `origin` is on
// the ray, `t_end` is where the ray leaves the grid.
fn sphere_trace(origin: vec3<f32>, dir: vec3<f32>, t_end: f32) -> f32 {
    let hit = grid.voxel_size * HIT_VOXELS;
    let min_step = grid.voxel_size * MIN_STEP_VOXELS;

    var t_outside = 0.0; // last t known to be outside the surface
    var t = 0.0;
    for (var i = 0u; i < MAX_STEPS && t <= t_end; i++) {
        let d = sdf(origin + dir * t);
        if (d < hit) {
            if (d >= 0.0) {
                return t;
            }
            if (i == 0u) {
                // The ray starts inside the solid. Like a mesh, it is not drawn from inside.
                return -1.0;
            }
            // Stepped inside: bisect between the last outside point and here.
            var lo = t_outside;
            var hi = t;
            for (var j = 0u; j < REFINE_STEPS; j++) {
                let mid = 0.5 * (lo + hi);
                if (sdf(origin + dir * mid) < 0.0) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            return hi;
        }
        t_outside = t;
        t += max(d, min_step);
    }
    return -1.0;
}

// Outward surface normal at `p` in the grid's space, from central differences.
fn sdf_normal(p: vec3<f32>) -> vec3<f32> {
    let e = vec2<f32>(grid.voxel_size * 0.5, 0.0);
    return normalize(vec3<f32>(
        sdf(p + e.xyy) - sdf(p - e.xyy),
        sdf(p + e.yxy) - sdf(p - e.yxy),
        sdf(p + e.yyx) - sdf(p - e.yyx),
    ));
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> Output {
    // The ray from the camera through this fragment, in the grid's space.
    let camera_local = (local_from_world * vec4<f32>(view.world_position, 1.0)).xyz;
    let through_local = (local_from_world * in.world_position).xyz;
    let dir = normalize(through_local - camera_local);

    let bounds = Box3(grid.min, grid.min + vec3<f32>(grid_side()));
    let span = ray_aabb_intersect(camera_local, dir, bounds);
    if (!span.hit) {
        discard;
    }

    let start = camera_local + dir * span.tmin;
    let t = sphere_trace(start, dir, span.tmax - span.tmin);
    if (t < 0.0) {
        discard;
    }

    let p_local = start + dir * t;
    let p_world = (world_from_local * vec4<f32>(p_local, 1.0)).xyz;
    // Normals transform by the inverse transpose of world_from_local, which is the
    // transpose of local_from_world. With w = 0 the translation drops out.
    let n_world = normalize((vec4<f32>(sdf_normal(p_local), 0.0) * local_from_world).xyz);

    var pbr_input = pbr_input_from_standard_material(in, is_front);
    pbr_input.world_position = vec4<f32>(p_world, 1.0);
    pbr_input.world_normal = n_world;
    pbr_input.N = n_world;
    pbr_input.V = normalize(view.world_position - p_world);

    var out: Output;
    out.color = main_pass_post_lighting_processing(pbr_input, apply_pbr_lighting(pbr_input));
    let clip = view.clip_from_world * vec4<f32>(p_world, 1.0);
    out.depth = clip.z / clip.w;
    return out;
}
