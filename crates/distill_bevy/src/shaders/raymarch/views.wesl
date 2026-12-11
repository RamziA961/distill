// The views the raymarcher draws, one function each, given the fragment's ray: the shaded
// surface, which the thin-wall view colours where the wall behind it is thin; the step
// count, every ray through the grid coloured by how many times it sampled the field; and
// the sign, every ray shaded by how much of it is inside the solid. Each discards the
// fragment if its ray shows nothing.

import distill_bevy::raymarch::{
    field::{grid, sdf, sdf_normal},
    march::{Inside, Trace, inside_length, sphere_trace, wall_thickness},
    ray::{Output, Ray, drawn_at, local_from_world, ray_at, world_from_local},
};

import bevy_pbr::{
    render::forward_io::VertexOutput,
    render::mesh_view_bindings::view,
    render::pbr_fragment::pbr_input_from_standard_material,
    render::pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

// The thickness under which the thin-wall view marks a wall, in the grid's units; none is
// marked at 0, before a model has set it.
@group(constants::MATERIAL_BIND_GROUP) @binding(107)
var<uniform> thin_wall: f32;

// Where the ray first meets the surface, in the part the section keeps.
fn trace(ray: Ray) -> Trace {
    if (ray.t_start > ray.t_end) {
        return Trace(-1.0, 0u);
    }
    let hit = sphere_trace(ray_at(ray, ray.t_start), ray.dir, ray.t_end - ray.t_start);
    var found = hit;
    if (hit.t >= 0.0) {
        found.t = ray.t_start + hit.t;
    }
    return found;
}

// The surface the ray meets, lit as the material's base colour, or in the thin-wall view
// (`thin_walls`) coloured where the wall behind it is thin.
fn shaded_view(in: VertexOutput, is_front: bool, ray: Ray, thin_walls: bool) -> Output {
    let t = trace(ray).t;
    if (t < 0.0) {
        discard;
    }
    let p_local = ray_at(ray, t);
    let p_world = (world_from_local * vec4<f32>(p_local, 1.0)).xyz;
    // Normals transform by the inverse transpose of world_from_local, which is the
    // transpose of local_from_world. With w = 0 the translation drops out.
    let n_local = sdf_normal(p_local);
    let n_world = normalize((vec4<f32>(n_local, 0.0) * local_from_world).xyz);

    var pbr_input = pbr_input_from_standard_material(in, is_front);
    if (thin_walls && thin_wall > 0.0) {
        let thickness = wall_thickness(p_local, n_local, thin_wall);
        pbr_input.material.base_color =
            thin_wall_color(thickness, thin_wall, pbr_input.material.base_color);
    }
    pbr_input.world_position = vec4<f32>(p_world, 1.0);
    pbr_input.world_normal = n_world;
    pbr_input.N = n_world;
    pbr_input.V = normalize(view.world_position - p_world);
    let color = main_pass_post_lighting_processing(pbr_input, apply_pbr_lighting(pbr_input));
    return drawn_at(color, p_local);
}

// Every ray through the grid costs something, so misses are drawn too, at the cuboid's
// far side.
fn step_count_view(ray: Ray) -> Output {
    let found = trace(ray);
    var p_local = ray.far;
    if (found.t >= 0.0) {
        p_local = ray_at(ray, found.t);
    }
    return drawn_at(step_count_color(found.samples), p_local);
}

// Drawn where the ray first goes inside, or at the far side if it never does but the grid's
// edge is inside; discarded if it stays outside.
fn sign_view(ray: Ray) -> Output {
    var inside = Inside(0.0, -1.0);
    if (ray.t_start <= ray.t_end) {
        inside = inside_length(ray_at(ray, ray.t_start), ray.dir, ray.t_end - ray.t_start);
    }
    // Where the ray enters the grid, unless the camera is in it, and where it leaves.
    let entering_inside = ray.t_in > 0.0 && sdf(ray_at(ray, ray.t_in)) < 0.0;
    let inside_at_edge = entering_inside || sdf(ray_at(ray, ray.t_out)) < 0.0;
    if (inside.length <= 0.0 && !inside_at_edge) {
        discard;
    }
    var p_local = ray.far;
    if (inside.t_first >= 0.0) {
        p_local = ray_at(ray, ray.t_start + inside.t_first);
    }
    return drawn_at(sign_color(inside.length / grid.voxel_size, inside_at_edge), p_local);
}

// Samples of the field at which the step-count view is fully red. Kept in step with
// `STEP_COUNT_SCALE` in Rust.
const STEP_COUNT_SCALE: f32 = 128.0;

// `samples` on a ramp from blue (none) through green to red (STEP_COUNT_SCALE or more), in
// linear light. Red minus blue rises steadily with the count, so it can be read back.
fn step_count_color(samples: u32) -> vec4<f32> {
    let h = clamp(f32(samples) / STEP_COUNT_SCALE, 0.0, 1.0);
    return vec4<f32>(h, 4.0 * h * (1.0 - h), 1.0 - h, 1.0);
}

// The base colour of the surface in the thin-wall view, before lighting: `base` where the
// wall is at least `threshold` thick; red where it is thinnest, through orange to yellow
// near `threshold`.
fn thin_wall_color(thickness: f32, threshold: f32, base: vec4<f32>) -> vec4<f32> {
    if (thickness >= threshold) {
        return base;
    }
    let h = clamp(thickness / threshold, 0.0, 1.0);
    return vec4<f32>(1.0, 0.85 * h, 0.0, 1.0);
}

// The inside length, in voxels, at which the sign view is two thirds of the way to its
// thick colour. Kept in step with `SIGN_SCALE_VOXELS`, and the colours with `SIGN_*_COLOR`,
// in Rust.
const SIGN_SCALE_VOXELS: f32 = 16.0;
const SIGN_THIN_COLOR: vec3<f32> = vec3<f32>(0.02, 0.06, 0.25);
const SIGN_THICK_COLOR: vec3<f32> = vec3<f32>(0.85, 0.95, 1.0);
const SIGN_EDGE_COLOR: vec3<f32> = vec3<f32>(1.0, 0.1, 0.05);

// The sign view's colour for a ray `voxels` long inside the solid, in linear light: light
// falls off through the solid as through tinted glass, from the thin colour to the thick.
// Red if the ray met the inside where it entered or left the grid, a sign error.
fn sign_color(voxels: f32, inside_at_edge: bool) -> vec4<f32> {
    if (inside_at_edge) {
        return vec4<f32>(SIGN_EDGE_COLOR, 1.0);
    }
    let h = 1.0 - exp(-voxels / SIGN_SCALE_VOXELS);
    return vec4<f32>(mix(SIGN_THIN_COLOR, SIGN_THICK_COLOR, h), 1.0);
}
