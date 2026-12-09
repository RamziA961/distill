// Draws the SDF stored in a 3D texture by sphere tracing it inside a proxy cuboid that
// covers the grid. Runs on the cuboid's back faces (front faces are culled), so it works
// with the camera both outside and inside the cuboid, and writes the depth of the surface
// it finds rather than of the cuboid. In the step-count view it draws every ray that
// crosses the grid, hit or not, coloured by how many times it sampled the field.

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

// What to draw: VIEW_SHADED or VIEW_STEP_COUNT.
@group(constants::MATERIAL_BIND_GROUP) @binding(105)
var<uniform> view_mode: u32;

const VIEW_SHADED: u32 = 0u;
const VIEW_STEP_COUNT: u32 = 1u;
// Samples of the field at which the step-count view is fully red. Kept in step with
// `STEP_COUNT_SCALE` in Rust.
const STEP_COUNT_SCALE: f32 = 128.0;

// Each step goes this share of the field's value. Between voxels the trilinear field can
// overstate the distance, so stepping all of it could cross a thin feature unseen.
const STEP_SCALE: f32 = 0.9;
// The smallest step, in voxels, so the march cannot stall near the surface.
const MIN_STEP_VOXELS: f32 = 0.25;
// Steps of the search for the zero crossing once the march has stepped inside.
const REFINE_STEPS: u32 = 8u;
// Upper bound on steps; at the smallest step this crosses a 256-voxel diagonal.
const MAX_STEPS: u32 = 2048u;

// Where a ray met the surface, as a distance along it, or a negative value if it did not;
// and how many times it sampled the field to find out.
struct Trace {
    t: f32,
    samples: u32,
}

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

// The field at `p` filtered with a cubic B-spline rather than linearly: smooth, so its
// gradient has no facets at voxel boundaries. Eight linear samples, each placed between two
// voxels so the hardware blends them in the right proportion.
fn sdf_smooth(p: vec3<f32>) -> f32 {
    let resolution = f32(grid.resolution);
    // In voxels, with voxel k's centre at k.
    let coord = (p - grid.min) / grid.voxel_size - 0.5;
    let i = floor(coord);
    let f = coord - i;
    let f2 = f * f;
    let f3 = f2 * f;
    // The B-spline's weights for voxels i - 1 to i + 2.
    let w0 = (1.0 - 3.0 * f + 3.0 * f2 - f3) / 6.0;
    let w1 = (4.0 - 6.0 * f2 + 3.0 * f3) / 6.0;
    let w2 = (1.0 + 3.0 * f + 3.0 * f2 - 3.0 * f3) / 6.0;
    let w3 = f3 / 6.0;
    let g0 = w0 + w1;
    let g1 = w2 + w3;
    // Where to sample between voxels i - 1 and i, and between i + 1 and i + 2, in texture
    // coordinates.
    let c0 = (i - 0.5 + w1 / g0) / resolution;
    let c1 = (i + 1.5 + w3 / g1) / resolution;

    var total = 0.0;
    for (var corner = 0u; corner < 8u; corner++) {
        let high = vec3<bool>((corner & 1u) != 0u, (corner & 2u) != 0u, (corner & 4u) != 0u);
        let uvw = select(c0, c1, high);
        let weight = select(g0, g1, high);
        total += weight.x * weight.y * weight.z
            * textureSampleLevel(sdf_texture, sdf_sampler, uvw, 0.0).r;
    }
    return total;
}

// Distance along the ray to where the field crosses zero, or a negative value if it does
// not before `t_end`, where the ray leaves the grid. A feature thinner than about a voxel
// may leave the field above zero all the way through, and is not drawn: the grid is too
// coarse to hold it, which is for its resolution to fix, not the march.
fn sphere_trace(origin: vec3<f32>, dir: vec3<f32>, t_end: f32) -> Trace {
    let min_step = grid.voxel_size * MIN_STEP_VOXELS;

    var d_outside = sdf(origin);
    var samples = 1u;
    if (d_outside < 0.0) {
        // The ray starts inside the solid. Like a mesh, it is not drawn from inside.
        return Trace(-1.0, samples);
    }
    var t_outside = 0.0; // the last t known to be outside the surface
    for (var i = 0u; i < MAX_STEPS && t_outside < t_end; i++) {
        let t = min(t_outside + max(d_outside * STEP_SCALE, min_step), t_end);
        let d = sdf(origin + dir * t);
        samples += 1u;
        if (d < 0.0) {
            let hit = zero_crossing(origin, dir, t_outside, d_outside, t, d);
            return Trace(hit, samples + REFINE_STEPS);
        }
        t_outside = t;
        d_outside = d;
    }
    return Trace(-1.0, samples);
}

// Where the field crosses zero between `lo`, outside, and `hi`, inside: regula falsi,
// halving the value kept at an end that stays put twice (the Illinois rule) so neither end
// stalls.
fn zero_crossing(
    origin: vec3<f32>,
    dir: vec3<f32>,
    lo_start: f32,
    d_lo_start: f32,
    hi_start: f32,
    d_hi_start: f32,
) -> f32 {
    var lo = lo_start;
    var d_lo = d_lo_start;
    var hi = hi_start;
    var d_hi = d_hi_start;
    var last_side = 0;
    for (var j = 0u; j < REFINE_STEPS; j++) {
        let t = lo + (hi - lo) * d_lo / (d_lo - d_hi);
        let d = sdf(origin + dir * t);
        if (d < 0.0) {
            hi = t;
            d_hi = d;
            if (last_side < 0) {
                d_lo *= 0.5;
            }
            last_side = -1;
        } else {
            lo = t;
            d_lo = d;
            if (last_side > 0) {
                d_hi *= 0.5;
            }
            last_side = 1;
        }
    }
    return lo + (hi - lo) * d_lo / (d_lo - d_hi);
}

// Outward surface normal at `p` in the grid's space, from central differences of the
// smooth field.
fn sdf_normal(p: vec3<f32>) -> vec3<f32> {
    let e = vec2<f32>(grid.voxel_size * 0.5, 0.0);
    return normalize(vec3<f32>(
        sdf_smooth(p + e.xyy) - sdf_smooth(p - e.xyy),
        sdf_smooth(p + e.yxy) - sdf_smooth(p - e.yxy),
        sdf_smooth(p + e.yyx) - sdf_smooth(p - e.yyx),
    ));
}

// `samples` on a ramp from blue (none) through green to red (STEP_COUNT_SCALE or more), in
// linear light. Red minus blue rises steadily with the count, so it can be read back.
fn step_count_color(samples: u32) -> vec4<f32> {
    let h = clamp(f32(samples) / STEP_COUNT_SCALE, 0.0, 1.0);
    return vec4<f32>(h, 4.0 * h * (1.0 - h), 1.0 - h, 1.0);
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
    let trace = sphere_trace(start, dir, span.tmax - span.tmin);
    if (view_mode == VIEW_STEP_COUNT) {
        // Every ray through the grid costs something, so misses are drawn too, at the
        // cuboid's far side, which is where this fragment is.
        var out: Output;
        out.color = step_count_color(trace.samples);
        var p_local = start + dir * trace.t;
        if (trace.t < 0.0) {
            p_local = through_local;
        }
        let clip = view.clip_from_world * world_from_local * vec4<f32>(p_local, 1.0);
        out.depth = clip.z / clip.w;
        return out;
    }
    let t = trace.t;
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
