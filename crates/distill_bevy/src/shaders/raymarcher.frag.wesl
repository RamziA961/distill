// Draws the SDF stored in a 3D texture by sphere tracing it inside a proxy cuboid that
// covers the grid. Runs on the cuboid's back faces (front faces are culled), so it works
// with the camera both outside and inside the cuboid, and writes the depth of the surface
// it finds rather than of the cuboid. In the step-count view it draws every ray that
// crosses the grid, hit or not, coloured by how many times it sampled the field. In the
// thin-wall view it colours the surface where the wall behind it is thin. In the sign view
// it draws every ray by how much of it is inside the solid, red where the grid's edge is
// inside. With the section on, it marches only the part of each ray the section keeps.
//
// This module only puts the pieces together: the field and its sampling are in
// `raymarch::field`, the march in `raymarch::march`, the section's clip in
// `raymarch::section`, and the colours of views that show what the march did in
// `raymarch::views`.

import distill::common_types::Box3;
import distill::util_fns::ray_aabb_intersect;
import distill_bevy::raymarch::{
    field::{grid, grid_side, sdf, sdf_normal},
    march::{Inside, Trace, inside_length, sphere_trace, wall_thickness},
    section::clip_to_section,
    views::{sign_color, step_count_color, thin_wall_color},
};

import bevy_pbr::{
    render::forward_io::VertexOutput,
    render::mesh_view_bindings::view,
    render::pbr_fragment::pbr_input_from_standard_material,
    render::pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

// Maps world space to the grid's space and back. Updated when the entity moves.
@group(constants::MATERIAL_BIND_GROUP) @binding(103)
var<uniform> local_from_world: mat4x4<f32>;

@group(constants::MATERIAL_BIND_GROUP) @binding(104)
var<uniform> world_from_local: mat4x4<f32>;

// What to draw: VIEW_SHADED, VIEW_STEP_COUNT, VIEW_THIN_WALLS or VIEW_SIGN.
@group(constants::MATERIAL_BIND_GROUP) @binding(105)
var<uniform> view_mode: u32;

const VIEW_SHADED: u32 = 0u;
const VIEW_STEP_COUNT: u32 = 1u;
const VIEW_THIN_WALLS: u32 = 2u;
const VIEW_SIGN: u32 = 3u;

// The thickness under which the thin-wall view marks a wall, in the grid's units; none is
// marked at 0, before a model has set it.
@group(constants::MATERIAL_BIND_GROUP) @binding(107)
var<uniform> thin_wall: f32;

struct Output {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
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

    let kept = clip_to_section(camera_local, dir, span.tmin, span.tmax);
    let start = camera_local + dir * kept.t_start;
    if (view_mode == VIEW_SIGN) {
        return sign_view(in, camera_local, dir, span.tmin, span.tmax, kept.t_start, kept.t_end);
    }
    var trace = Trace(-1.0, 0u);
    if (kept.t_start <= kept.t_end) {
        trace = sphere_trace(start, dir, kept.t_end - kept.t_start);
    }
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
    let n_local = sdf_normal(p_local);
    let n_world = normalize((vec4<f32>(n_local, 0.0) * local_from_world).xyz);

    var pbr_input = pbr_input_from_standard_material(in, is_front);
    if (view_mode == VIEW_THIN_WALLS && thin_wall > 0.0) {
        let thickness = wall_thickness(p_local, n_local, thin_wall);
        pbr_input.material.base_color =
            thin_wall_color(thickness, thin_wall, pbr_input.material.base_color);
    }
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

// The sign view for the ray from `camera` along `dir`: it crosses the grid from `t_in` to
// `t_out`, and the section keeps `t_start` to `t_end` of it. Drawn where the ray first goes
// inside, or at the cuboid's far side if it never does but the grid's edge is inside.
fn sign_view(
    in: VertexOutput,
    camera: vec3<f32>,
    dir: vec3<f32>,
    t_in: f32,
    t_out: f32,
    t_start: f32,
    t_end: f32,
) -> Output {
    var inside = Inside(0.0, -1.0);
    if (t_start <= t_end) {
        inside = inside_length(camera + dir * t_start, dir, t_end - t_start);
    }
    // Where the ray enters the grid, unless the camera is in it, and where it leaves.
    let entering_inside = t_in > 0.0 && sdf(camera + dir * t_in) < 0.0;
    let inside_at_edge = entering_inside || sdf(camera + dir * t_out) < 0.0;
    if (inside.length <= 0.0 && !inside_at_edge) {
        discard;
    }
    var p_local = (local_from_world * in.world_position).xyz;
    if (inside.t_first >= 0.0) {
        p_local = camera + dir * (t_start + inside.t_first);
    }
    var out: Output;
    out.color = sign_color(inside.length / grid.voxel_size, inside_at_edge);
    let clip = view.clip_from_world * world_from_local * vec4<f32>(p_local, 1.0);
    out.depth = clip.z / clip.w;
    return out;
}
